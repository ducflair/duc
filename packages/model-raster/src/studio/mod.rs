//! Studio mode: parts in their render materials in a lit room, with soft shadows. It always shows
//! whole parts without edges, so sections, zebra stripes and the other display settings do nothing.
//! Images leave the room itself out and keep a transparent background, darkened by the shadows.

mod backdrop;
mod cube;
mod depth;
mod light;
mod material;
mod occlusion;
mod shadow;
mod sky;
mod tone;

use std::rc::Rc;

use crate::camera::{Camera, Rect};
use crate::canvas::{opaque, Canvas, Fragment, Paint};
use crate::math::{add, dot, mix, narrow, norm, scale, sub, transform, Bounds, V3};
use crate::render::Image;
use crate::scene::{Appearance, Scene};
use crate::triangles::{clip_triangle, place_vertices, winding, Vertex};
use crate::view::{StudioView, Up, View};

use backdrop::Backdrop;
use depth::{across_surface, screen_depth, DepthMap};
use light::{Behind, StudioLight, Surroundings};
use material::{world_at, Material, Shelf, Spot, Wrap};
use occlusion::Occlusion;
use shadow::Shadows;
use sky::{Panorama, Sky};
use tone::Tone;

/// Longest shadow to keep in the picture, relative to the model's height.
const MAX_SHADOW_LENGTH: f32 = 1.5;
/// Faintest shadow that still counts as part of the picture.
const VISIBLE_SHADOW: f32 = 4.5 / 255.;
/// Where most of the light in the built-in room comes from, with y pointing up.
const ROOM_LAMP: V3 = [0.3, 0.8, 0.5];

pub fn render(scene: Scene, view: &View, model: Bounds, panorama: Option<&[u8]>) -> Result<Image, String> {
    let studio = &view.studio;
    let (surroundings, lamp) = surroundings(&studio.environment, panorama);
    let sun = lamp.filter(|_| studio.shadow_intensity > 0.).map(|lamp| turned_with_room(lamp, studio, view.camera.up));
    let bounds = sun.map_or(scene.bounds(), |sun| with_shadow(scene.bounds(), sun, view.camera.up));
    let camera = Camera::new(view, bounds, model, view.width as usize, view.height as usize);
    let stage = Stage::new(&scene, &camera, studio);
    if stage.surfaces.is_empty() {
        return Err("Nothing is visible in this view".into());
    }
    let effects = Effects {
        shadows: sun.map(|sun| Shadows::cast(&stage, &camera, sun, model, studio)),
        occlusion: if studio.ao_intensity > 0. { Occlusion::gather(&stage, &camera, studio.ao_intensity) } else { None },
        view: camera.clone(),
    };
    let mut camera = camera;
    if view.trim {
        let area = stage.covered_area(&camera, effects.shadows.as_ref()).ok_or("Nothing is visible in this view")?;
        camera.frame(area, f64::from(view.long_edge), view.trim_padding);
    }
    let look = Look { light: StudioLight::new(surroundings, studio, view.camera.up), tone: Tone::new(&studio.tone_mapping, studio.exposure), effects };
    Ok(look.paint(&stage, &camera).into())
}

/// The light around the model and the direction of the brightest lamp in it. Without a readable
/// panorama the built-in room takes over, as in the viewer.
fn surroundings(environment: &str, panorama: Option<&[u8]>) -> (Surroundings, Option<V3>) {
    match environment {
        "none" => (Surroundings::Nothing, None),
        "studio" => (Surroundings::room(), Some(ROOM_LAMP)),
        _ => match panorama.and_then(Panorama::read) {
            Some(panorama) => (Surroundings::Sky(Box::new(Sky::new(&panorama))), panorama.brightest()),
            None => (Surroundings::room(), Some(ROOM_LAMP)),
        },
    }
}

/// A direction in the room as one in the world.
fn turned_with_room(direction: V3, studio: &StudioView, up: Up) -> V3 {
    let [x, y, z] = norm(direction);
    let (sin, cos) = studio.env_rotation.to_radians().sin_cos();
    match up {
        Up::Z => [x * cos + z * sin, x * sin - z * cos, y],
        Up::Y => [x * cos + z * sin, y, z * cos - x * sin],
    }
}

/// Grows the bounds by the shadow on the floor, so that framing them does not cut it off.
fn with_shadow(bounds: Bounds, sun: V3, up: Up) -> Bounds {
    let vertical = if up == Up::Y { 1 } else { 2 };
    let mut offset = scale(sun, -1. / sun[vertical]);
    offset[vertical] = 0.;
    let length = dot(offset, offset).sqrt();
    let height = bounds.max[vertical] - bounds.min[vertical];
    let offset = scale(offset, height * (MAX_SHADOW_LENGTH / length.max(1e-6)).min(1.));
    let shadow = bounds.corners().map(|mut corner| {
        corner[vertical] = bounds.min[vertical];
        add(corner, offset)
    });
    bounds.union(Bounds::of(shadow.iter()))
}

#[derive(Clone, Copy, PartialEq)]
enum Facing {
    Front,
    Back,
}

/// One side of a part's faces.
struct Surface {
    part: usize,
    facing: Facing,
    material: Rc<Material>,
    wrap: Option<Wrap>,
}

impl Surface {
    /// Whether the material fills this point of a triangle.
    fn covers(&self, corners: &[Vertex; 3], weights: V3) -> bool {
        if !self.material.has_holes() {
            return true;
        }
        let fragment = Fragment { pixel: [0; 2], weights, weights_right: weights, weights_down: weights };
        let normal = norm(mix(weights, corners[0].normal, corners[1].normal, corners[2].normal));
        !self.material.is_hole(&Spot { corners, fragment: &fragment, normal, from_behind: false, wrap: self.wrap.as_ref() })
    }

    /// Solid parts are drawn first, then clear ones, then those that mix with what is behind.
    fn turn(&self) -> u8 {
        if self.material.blends { 2 } else { u8::from(self.material.transmission > 0.) }
    }
}

struct Stage<'a> {
    scene: &'a Scene,
    /// In drawing order: from near to far, except for blended surfaces.
    surfaces: Vec<Surface>,
}

impl Stage<'_> {
    fn new<'a>(scene: &'a Scene, camera: &Camera, studio: &StudioView) -> Stage<'a> {
        let mut shelf = Shelf::new(scene.materials.as_ref(), studio);
        let mut surfaces = Vec::new();
        for (index, part) in scene.parts.iter().enumerate() {
            let mesh = &scene.meshes[part.mesh];
            let Appearance::Faces { faces: true, show_back, .. } = part.appearance else { continue };
            if mesh.triangles.is_empty() {
                continue;
            }
            let distance = -camera.to_view(transform(&part.transform.to_f32(), mesh.face_bounds.center()))[2];
            let material = shelf.material(part);
            let is_wrapped = material.has_pictures() && (mesh.uvs.is_empty() || studio.texture_mapping == "triplanar");
            for facing in [Facing::Front, Facing::Back] {
                if facing == Facing::Front || show_back || material.double_sided {
                    let wrap = is_wrapped.then(|| Wrap::new(part, mesh));
                    surfaces.push((distance, Surface { part: index, facing, material: material.clone(), wrap }));
                }
            }
        }
        surfaces.sort_by(|(a, first), (b, second)| {
            let by_distance = if first.material.blends { b.total_cmp(a) } else { a.total_cmp(b) };
            first.turn().cmp(&second.turn()).then(by_distance)
        });
        Stage { scene, surfaces: surfaces.into_iter().map(|(_, surface)| surface).collect() }
    }

    /// Calls `emit` with every triangle, whichever way it faces.
    fn each_triangle(&self, camera: &Camera, mut emit: impl FnMut(&Surface, [Vertex; 3])) {
        let mut vertices = Vec::new();
        for surface in &self.surfaces {
            let part = &self.scene.parts[surface.part];
            let mesh = &self.scene.meshes[part.mesh];
            place_vertices(mesh, &part.transform.to_f32(), camera, &mut vertices);
            for triangle in &mesh.triangles {
                emit(surface, triangle.map(|i| vertices[i as usize]));
            }
        }
    }

    /// Calls `emit` with every triangle whose drawn side faces the camera, and its flat direction.
    fn each_visible(&self, camera: &Camera, mut emit: impl FnMut(&Surface, [Vertex; 3], V3)) {
        self.each_triangle(camera, |surface, corners| {
            clip_triangle(camera, corners, |corners| {
                let facing = winding(corners.map(|corner| corner.screen));
                if facing == 0. || (facing > 0.) != (surface.facing == Facing::Front) {
                    return;
                }
                let [a, b, c] = corners.map(|corner| corner.world);
                let flat = norm(crate::math::cross(sub(b, a), sub(c, a)));
                emit(surface, corners, if surface.facing == Facing::Front { flat } else { scale(flat, -1.) });
            });
        });
    }

    /// Calls `won` with each pixel a triangle is nearest in, and its flat direction in view space.
    fn draw_depth(&self, camera: &Camera, map: &mut DepthMap, mut won: impl FnMut(usize, V3)) {
        self.each_visible(camera, |surface, corners, flat| {
            if surface.material.blends {
                return;
            }
            let flat = camera.direction_to_view(flat);
            let placed = corners.map(|corner| screen_depth(camera, &corner));
            map.triangle(placed, |weights| surface.covers(&corners, across_surface(camera, &placed, weights)), |pixel| won(pixel, flat));
        });
    }

    /// The viewport area taken by the parts and their shadows.
    fn covered_area(&self, camera: &Camera, shadows: Option<&Shadows>) -> Option<Rect> {
        let parts = camera.area_of(self.surfaces.iter().flat_map(|surface| {
            let part = &self.scene.parts[surface.part];
            let m = part.transform.to_f32();
            self.scene.meshes[part.mesh].vertices.iter().map(move |vertex| transform(&m, *vertex))
        }));
        let (width, height) = (camera.width as f64, camera.height as f64);
        let Some(mut area) = parts else {
            return Some(Rect { min: [0.; 2], max: [width, height] });
        };
        for y in 0..camera.height {
            for x in 0..camera.width {
                let at = [(x as f32 + 0.5) / width as f32, (y as f32 + 0.5) / height as f32];
                if shadows.is_some_and(|shadows| shadows.on_background(at) > VISIBLE_SHADOW) {
                    area.min = [area.min[0].min(x as f64), area.min[1].min(y as f64)];
                    area.max = [area.max[0].max(x as f64 + 1.), area.max[1].max(y as f64 + 1.)];
                }
            }
        }
        Some(area)
    }
}

/// Screen-space effects, worked out for the whole view before it is cropped.
struct Effects {
    view: Camera,
    shadows: Option<Shadows>,
    occlusion: Option<Occlusion>,
}

struct Look {
    light: StudioLight,
    tone: Tone,
    effects: Effects,
}

/// What a pixel shows so far, for translucent parts to mix with.
#[derive(Clone, Copy)]
struct Shown {
    /// Linear, multiplied by the alpha.
    color: V3,
    alpha: f32,
    /// Light left by the occlusion of the surface behind.
    open: f32,
}

impl Look {
    fn paint(&self, stage: &Stage, camera: &Camera) -> Canvas {
        let mut canvas = Canvas::new(camera.width, camera.height);
        let to_view = camera.lens().pixels_in(&self.effects.view.lens());
        let view_size = [self.effects.view.width as f32, self.effects.view.height as f32];
        let in_view = |pixel: [usize; 2]| -> [f32; 2] { std::array::from_fn(|k| (pixel[k] as f32 + 0.5) * to_view[k][0] + to_view[k][1]) };
        let across_view = |pixel: [usize; 2]| -> [f32; 2] {
            let at = in_view(pixel);
            [at[0] / view_size[0], at[1] / view_size[1]]
        };
        // The viewer softens highlights by how much the surface turns within half a pixel of the view.
        let turn_scale = 0.5 / to_view[0][0];
        let has = |test: fn(&Material) -> bool| stage.surfaces.iter().any(|surface| test(&surface.material));
        let has_blends = has(|material| material.blends);
        let has_rough_glass = has(|material| material.transmission > 0. && (material.roughness > 0. || material.has_pictures()));
        let mut backdrop = has(|material| material.transmission > 0.).then(|| Backdrop::new(camera.width, camera.height));
        let mut is_soft = !has_rough_glass;
        let nothing = Shown { color: [0.; 3], alpha: 0., open: 1. };
        let mut shown = if has_blends { vec![nothing; camera.width * camera.height] } else { Vec::new() };

        stage.each_visible(camera, |surface, corners, flat| {
            let material = &*surface.material;
            let from_behind = surface.facing == Facing::Back;
            let is_clear = material.transmission > 0.;
            if let Some(backdrop) = backdrop.as_mut().filter(|_| is_clear && !is_soft) {
                backdrop.soften();
                is_soft = true;
            }
            let sign = if from_behind { -1. } else { 1. };
            let [normal_a, normal_b, normal_c] = corners.map(|corner| scale(corner.normal, sign));
            let is_flat = normal_a == normal_b && normal_b == normal_c;
            let is_even = is_flat && camera.ortho && !is_clear && material.is_even();
            let flat_in_view = camera.direction_to_view(flat);
            let mut reusable = None;
            let paint = Paint { alpha: 1., write_depth: !material.blends, depth_offset: [0., 0.] };
            canvas.triangle(corners.map(|corner| corner.screen), &paint, |fragment: &Fragment| {
                let pixel = fragment.pixel;
                let index = pixel[1] * camera.width + pixel[0];
                let world = world_at(&corners, fragment.weights);
                let (color, alpha, opacity) = match reusable {
                    Some(lit) => lit,
                    None => {
                        let normal_at = |weights| norm(mix(weights, normal_a, normal_b, normal_c));
                        let normal = normal_at(fragment.weights);
                        let skin = material.at(&Spot { corners: &corners, fragment, normal, from_behind, wrap: surface.wrap.as_ref() })?;
                        let to_camera = if camera.ortho { narrow(camera.axes[2]) } else { norm(sub(narrow(camera.position), world)) };
                        let extra_roughness = if is_flat {
                            0.
                        } else {
                            [fragment.weights_right, fragment.weights_down]
                                .map(|weights| camera.direction_to_view(sub(normal_at(weights), normal)))
                                .iter()
                                .flatten()
                                .fold(0f32, |most, change| most.max(change.abs()))
                                * turn_scale
                        };
                        let behind = |roughness: f32| {
                            let backdrop = backdrop.as_ref().expect("clear parts come with a backdrop");
                            // The viewer blurs by a share of its own resolution.
                            let blur = view_size[0].log2() * roughness * (material.ior * 2. - 2.).clamp(0., 1.) - to_view[0][0].log2();
                            let blur = if blur < 1. { 0. } else { blur };
                            let through = |ior: f32| {
                                if skin.thickness <= 0. {
                                    return backdrop.at(pixel.map(|v| v as f32 + 0.5), blur);
                                }
                                let exit = camera.project(add(world, scale(refracted(to_camera, skin.normal, ior), skin.thickness)));
                                backdrop.at([exit[0], exit[1]], blur)
                            };
                            if material.dispersion <= 0. {
                                return through(material.ior);
                            }
                            let spread = (material.ior - 1.) * 0.025 * material.dispersion;
                            let split = [material.ior - spread, material.ior, material.ior + spread].map(through);
                            Behind { color: std::array::from_fn(|k| split[k].color[k]), alpha: split.iter().map(|behind| behind.alpha).sum::<f32>() / 3. }
                        };
                        let (color, alpha) = self.light.shade(&skin, to_camera, extra_roughness, behind);
                        (color, alpha, skin.opacity)
                    }
                };
                if is_even {
                    reusable = Some((color, alpha, opacity));
                }
                if let Some(backdrop) = backdrop.as_mut().filter(|_| !is_clear && !material.blends) {
                    backdrop.put(pixel, color);
                }
                let (color, alpha, open) = if material.blends {
                    let below = shown[index];
                    let mixed = std::array::from_fn(|k| color[k] * opacity + below.color[k] * (1. - opacity));
                    (mixed, opacity + below.alpha * (1. - opacity), below.open)
                } else {
                    let open = self.effects.occlusion.as_ref().map_or(1., |occlusion| occlusion.light(in_view(pixel), narrow(camera.to_view(world)), flat_in_view));
                    (color, alpha, open)
                };
                if has_blends {
                    shown[index] = Shown { color, alpha, open };
                }
                let left = open * self.effects.shadows.as_ref().map_or(1., |shadows| shadows.light_on_part(across_view(pixel)));
                let mut ink = opaque(self.tone.encode(scale(color, left)));
                ink[3] = (alpha.clamp(0., 1.) * 255. + 0.5) as u8;
                Some(ink)
            });
        });
        if let Some(shadows) = &self.effects.shadows {
            canvas.darken_background(|pixel| (shadows.on_background(across_view(pixel)).clamp(0., 1.) * 255. + 0.5) as u8);
        }
        canvas
    }
}

/// Which way light from the camera goes on inside a surface.
fn refracted(to_camera: V3, normal: V3, ior: f32) -> V3 {
    let (ratio, facing) = (1. / ior, dot(normal, to_camera));
    let rest = 1. - ratio * ratio * (1. - facing * facing);
    if rest < 0. {
        return [0.; 3];
    }
    norm(add(scale(to_camera, -ratio), scale(normal, ratio * facing - rest.sqrt())))
}
