//! Turns a scene and a view into draw calls, in the order the viewer paints them.

use crate::camera::{Camera, Rect};
use crate::canvas::{opaque, Canvas, Corner, Fragment, Paint};
use crate::math::{add, lerp, mix, narrow, norm, scale, sub, transform, Bounds, V3};
use crate::scene::{Appearance, Mesh, Part, Scene};
use crate::shading::{hex_to_srgb, linear_to_srgb, quantize, srgb_to_linear, Light, Zebra};
use crate::studio;
use crate::triangles::{clip_triangle, place_vertices, winding, Vertex};
use crate::view::{Cut, View};

const MAX_SIDE: u32 = 8192;
/// Parts painted after the opaque ones: edges, points on them and translucent faces.
const OVERLAY: i32 = 999;

pub struct Image {
    pub width: usize,
    pub height: usize,
    /// Straight-alpha RGBA on a transparent background.
    pub pixels: Vec<u8>,
}

pub fn render(mut scene: Scene, view: &View, panorama: Option<&[u8]>) -> Result<Image, String> {
    if view.width == 0 || view.height == 0 || view.width.max(view.height).max(view.long_edge) > MAX_SIDE {
        return Err("Invalid image size".into());
    }
    let model = scene.bounds();
    if model.is_empty() {
        return Err("The model has no geometry to draw".into());
    }
    if scene.has_own_explode() {
        scene.parts.iter_mut().for_each(|part| part.transform = part.exploded);
    } else if view.explode.active && view.explode.value > 0. && !scene.is_ifc {
        explode(&mut scene, model, view.explode.value.min(3.));
    }
    if view.studio.active {
        return studio::render(scene, view, model, panorama);
    }
    let cut = view.clipping.cut(model);
    let mut painter = Painter {
        camera: Camera::new(view, scene.bounds(), model, view.width as usize, view.height as usize),
        zebra: view.zebra.active.then(|| Zebra::new(&view.zebra)).transpose()?,
        scene,
        view,
        cut,
    };
    if !view.trim {
        return Ok(painter.paint().into());
    }
    let padding = view.trim_padding.max(painter.overlay_reach());
    if let Some(area) = painter.projected_area() {
        painter.camera.frame(area, f64::from(view.long_edge), padding);
    }
    let mut canvas = painter.paint();
    let drawn = canvas.drawn_area().ok_or("Nothing is visible in this view")?;
    if painter.cut.is_active() {
        // A section can remove whole ends of the model, so frame what is left of it.
        let left = (0..2).map(|k| drawn.max[k] - drawn.min[k]).fold(0., f64::max);
        if left < f64::from(view.long_edge) * 0.98 {
            painter.camera.frame(drawn, f64::from(view.long_edge), padding);
            canvas = painter.paint();
        }
    }
    Ok(canvas.into())
}

impl From<Canvas> for Image {
    fn from(canvas: Canvas) -> Image {
        Image { width: canvas.width, height: canvas.height, pixels: canvas.resolve() }
    }
}

/// Moves every part away from the middle by 1.5 times its distance at 100%, as the viewer does.
fn explode(scene: &mut Scene, model: Bounds, amount: f32) {
    let mut around = model;
    if scene.parts.iter().any(|part| matches!(part.appearance, Appearance::Faces { solid: true, .. })) {
        // The viewer's hidden section planes take part in finding the middle. They are squares
        // sized from the farthest corner and parked just outside the model.
        let farthest = [model.min, model.max].map(|p| p.iter().map(|v| v * v).sum::<f32>().sqrt());
        let half_side = 1.1 * farthest[0].max(farthest[1]);
        let (center, half) = (model.center(), model.half_extent());
        for k in 0..3 {
            around.min[k] = around.min[k].min(-half_side);
            around.max[k] = around.max[k].max(half_side).max(center[k] + half[k] * 1.05);
        }
    }
    let middle = around.center();
    let offsets: Vec<V3> = scene.parts.iter().map(|part| scale(sub(scene.part_bounds(part).center(), middle), 1.5 * amount)).collect();
    for (part, offset) in scene.parts.iter_mut().zip(offsets) {
        part.transform.translate(offset);
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Pass {
    Back,
    Front,
    Zebra,
    /// Both sides of a face covered by a picture.
    Cover,
    Edges,
    Points,
}

struct Draw {
    part: usize,
    pass: Pass,
    order: i32,
    distance: f64,
    paint: Paint,
}

struct Painter<'a> {
    scene: Scene,
    view: &'a View,
    camera: Camera,
    zebra: Option<Zebra>,
    cut: Cut,
}

impl Painter<'_> {
    /// How far lines and points extend past their coordinates, in pixels.
    fn overlay_reach(&self) -> f64 {
        self.scene.parts.iter().map(|part| match part.appearance {
            Appearance::Edges { width, .. } => width,
            Appearance::Points { size } => size,
            Appearance::Faces { .. } => 0.,
        }).fold(0., f32::max) as f64 / 2.
    }

    /// The viewport area the model covers, or `None` when part of it is behind the camera.
    fn projected_area(&self) -> Option<Rect> {
        self.camera.area_of(self.scene.parts.iter().flat_map(|part| {
            let mesh = &self.scene.meshes[part.mesh];
            let m = part.transform.to_f32();
            let points: Box<dyn Iterator<Item = &V3>> = match part.appearance {
                Appearance::Points { .. } => Box::new(mesh.points.iter()),
                Appearance::Faces { faces: true, edges: false, .. } => Box::new(mesh.vertices.iter()),
                Appearance::Faces { faces: false, .. } | Appearance::Edges { .. } => Box::new(mesh.edges.iter().flatten()),
                Appearance::Faces { .. } => Box::new(mesh.vertices.iter().chain(mesh.edges.iter().flatten())),
            };
            points.map(move |point| transform(&m, *point))
        }))
    }

    fn draws(&self) -> Vec<Draw> {
        let display = &self.view.display;
        let mut draws = Vec::new();
        for (index, part) in self.scene.parts.iter().enumerate() {
            let mesh = &self.scene.meshes[part.mesh];
            let m = part.transform.to_f32();
            let distance = |bounds: Bounds| -self.camera.to_view(transform(&m, bounds.center()))[2];
            let mut push = |pass, order, distance, paint| draws.push(Draw { part: index, pass, order, distance, paint });
            let overlay = |write_depth| Paint { alpha: 1., write_depth, depth_offset: [-1., -1.] };
            match &part.appearance {
                Appearance::Faces { show_back, faces, edges, alpha, .. } => {
                    let write_depth = *alpha >= 1. && !display.transparent;
                    let shown_alpha = if display.transparent { alpha * self.view.material.default_opacity } else { *alpha };
                    let order = if *alpha < 1. { OVERLAY } else { 0 };
                    let paint = |units| Paint { alpha: shown_alpha, write_depth, depth_offset: [1., units] };
                    if part.cover.is_some() {
                        push(Pass::Cover, 0, distance(mesh.face_bounds), Paint { alpha: 1., write_depth: true, depth_offset: [0., 0.] });
                    } else if *faces && !mesh.triangles.is_empty() {
                        let distance = distance(mesh.face_bounds);
                        // Sections open solids up, so their inside has to show.
                        if *show_back || self.cut.is_active() {
                            push(Pass::Back, order, distance, paint(2.));
                        }
                        if self.zebra.is_some() {
                            push(Pass::Zebra, -1, 0., Paint { alpha: 1., write_depth: true, depth_offset: [0., 0.] });
                        } else {
                            push(Pass::Front, order, distance, paint(1.));
                        }
                    }
                    if *edges && !mesh.edges.is_empty() {
                        push(Pass::Edges, OVERLAY, distance(mesh.edge_bounds), overlay(write_depth));
                    }
                }
                Appearance::Edges { .. } if !mesh.edges.is_empty() => {
                    push(Pass::Edges, OVERLAY, distance(mesh.edge_bounds), overlay(!display.transparent));
                }
                Appearance::Points { .. } if !mesh.points.is_empty() => {
                    let paint = Paint { alpha: 1., write_depth: !display.transparent, depth_offset: [0., 0.] };
                    push(Pass::Points, 0, distance(Bounds::of(mesh.points.iter())), paint);
                }
                _ => {}
            }
        }
        // Far to near, keeping the order of parts at the same distance.
        draws.sort_by(|a, b| a.order.cmp(&b.order).then(b.distance.total_cmp(&a.distance)));
        draws
    }

    fn paint(&self) -> Canvas {
        let mut canvas = Canvas::new(self.camera.width, self.camera.height);
        let light = Light::new(&self.view.material, narrow(self.camera.position));
        let mut vertices = Vec::new();
        for draw in self.draws() {
            let part = &self.scene.parts[draw.part];
            let mesh = &self.scene.meshes[part.mesh];
            match draw.pass {
                Pass::Edges => self.paint_edges(&mut canvas, part, mesh, &draw.paint),
                Pass::Points => self.paint_points(&mut canvas, part, mesh, &draw.paint),
                Pass::Cover => self.paint_cover(&mut canvas, part, mesh, &draw.paint, &mut vertices),
                _ => self.paint_faces(&mut canvas, part, mesh, &draw, &light, &mut vertices),
            }
        }
        canvas
    }

    fn paint_faces(&self, canvas: &mut Canvas, part: &Part, mesh: &Mesh, draw: &Draw, light: &Light, vertices: &mut Vec<Vertex>) {
        let m = part.transform.to_f32();
        place_vertices(mesh, &m, &self.camera, vertices);
        let solid = matches!(part.appearance, Appearance::Faces { solid: true, .. });
        let base = srgb_to_linear(hex_to_srgb(part.color));
        let back = if solid {
            hex_to_srgb(part.color)
        } else {
            linear_to_srgb(lerp(srgb_to_linear(hex_to_srgb(self.view.material.edge_color)), [1.; 3], 0.15))
        };
        let surface = Surface { painter: self, light, pass: draw.pass, base, back: quantize(back) };
        for triangle in &mesh.triangles {
            let corners = triangle.map(|i| vertices[i as usize]);
            if self.view.display.wireframe && draw.pass != Pass::Zebra {
                surface.outline(canvas, corners, &draw.paint);
            } else {
                clip_triangle(&self.camera, corners, |corners| surface.fill(canvas, corners, &draw.paint));
            }
        }
    }

    fn paint_cover(&self, canvas: &mut Canvas, part: &Part, mesh: &Mesh, paint: &Paint, vertices: &mut Vec<Vertex>) {
        let Some(cover) = &part.cover else { return };
        place_vertices(mesh, &part.transform.to_f32(), &self.camera, vertices);
        for (vertex, own) in vertices.iter_mut().zip(&mesh.vertices) {
            vertex.uv = [0, 1].map(|k| own[k] / cover.size[k] + 0.5);
        }
        for triangle in &mesh.triangles {
            clip_triangle(&self.camera, triangle.map(|i| vertices[i as usize]), |corners| {
                canvas.triangle(corners.map(|v| v.screen), paint, |fragment: &Fragment| {
                    if self.cut.is_active() && self.cut.removes(mix(fragment.weights, corners[0].world, corners[1].world, corners[2].world)) {
                        return None;
                    }
                    let Some(picture) = &cover.picture else { return Some(opaque([255; 3])) };
                    let (at, spread) = fragment.picture_position(&corners.map(|v| v.uv));
                    let [red, green, blue, _] = picture.sample(at, &spread);
                    Some(opaque(quantize(linear_to_srgb([red, green, blue]))))
                });
            });
        }
    }

    /// Calls `emit` with every visible stretch of a world-space segment.
    fn visible_segments(&self, a: V3, b: V3, mut emit: impl FnMut(Corner, Corner, f32)) {
        let (from, to) = (self.camera.guard_distances(a), self.camera.guard_distances(b));
        let (mut start, mut end) = (0f64, 1f64);
        for k in 0..5 {
            if from[k] < 0. && to[k] < 0. {
                return;
            }
            let t = from[k] / (from[k] - to[k]);
            if from[k] < 0. {
                start = start.max(t);
            } else if to[k] < 0. {
                end = end.min(t);
            }
        }
        if start >= end {
            return;
        }
        let (p, q) = (lerp(a, b, start as f32), lerp(a, b, end as f32));
        let mut pass_on = |t0: f32, t1: f32| {
            let middle = start as f32 + (end - start) as f32 * (t0 + t1) / 2.;
            emit(self.camera.project(lerp(p, q, t0)), self.camera.project(lerp(p, q, t1)), middle);
        };
        if self.cut.is_active() {
            self.cut.segments(p, q, pass_on);
        } else {
            pass_on(0., 1.);
        }
    }

    fn paint_edges(&self, canvas: &mut Canvas, part: &Part, mesh: &Mesh, paint: &Paint) {
        let m = part.transform.to_f32();
        let (width, own_color, segment_colors): (f32, u32, &[u32]) = match &part.appearance {
            Appearance::Edges { width, segment_colors } => (*width, part.color, segment_colors),
            _ => (1., self.view.material.edge_color, &[]),
        };
        let color = quantize(hex_to_srgb(if self.view.display.black_edges { 0 } else { own_color }));
        for (index, [a, b]) in mesh.edges.iter().enumerate() {
            let color = segment_colors.get(index).map_or(color, |own| quantize(hex_to_srgb(*own)));
            self.visible_segments(transform(&m, *a), transform(&m, *b), |a, b, _| canvas.line(a, b, width, false, color, paint));
        }
    }

    fn paint_points(&self, canvas: &mut Canvas, part: &Part, mesh: &Mesh, paint: &Paint) {
        let Appearance::Points { size } = part.appearance else { return };
        let m = part.transform.to_f32();
        let color = quantize(hex_to_srgb(part.color));
        for point in &mesh.points {
            let world = transform(&m, *point);
            if self.camera.guard_distances(world)[0] >= 0. && !(self.cut.is_active() && self.cut.removes(world)) {
                canvas.point(self.camera.project(world), size, color, paint);
            }
        }
    }
}

struct Surface<'a> {
    painter: &'a Painter<'a>,
    light: &'a Light,
    pass: Pass,
    base: V3,
    back: [u8; 3],
}

impl Surface<'_> {
    fn to_camera(&self, world: V3) -> V3 {
        let camera = &self.painter.camera;
        if camera.ortho { narrow(camera.axes[2]) } else { norm(sub(narrow(camera.position), world)) }
    }

    fn fill(&self, canvas: &mut Canvas, corners: [Vertex; 3], paint: &Paint) {
        let [a, b, c] = corners.map(|v| v.screen);
        let facing = winding([a, b, c]);
        if facing == 0. || (self.pass != Pass::Zebra && (facing > 0.) != (self.pass == Pass::Front)) {
            return;
        }
        let [world_a, world_b, world_c] = corners.map(|v| v.world);
        let [normal_a, normal_b, normal_c] = corners.map(|v| v.normal);
        let cut = &self.painter.cut;
        // Zebra stripes ignore sections in the viewer.
        let removed = corners.map(|v| cut.is_active() && self.pass != Pass::Zebra && cut.removes(v.world));
        let partly_cut = cut.is_active() && self.pass != Pass::Zebra && (cut.all || removed.contains(&true));
        if removed == [true; 3] && cut.planes.len() == 1 {
            return;
        }
        let flat = normal_a == normal_b && normal_b == normal_c;
        let mut reusable = (self.pass == Pass::Back).then_some(self.back);
        canvas.triangle([a, b, c], paint, |fragment: &Fragment| {
            let world = || mix(fragment.weights, world_a, world_b, world_c);
            if partly_cut && cut.removes(world()) {
                return None;
            }
            if let Some(color) = reusable {
                return Some(opaque(color));
            }
            let normal_at = |weights| norm(mix(weights, normal_a, normal_b, normal_c));
            let normal = normal_at(fragment.weights);
            if let (Pass::Zebra, Some(zebra)) = (self.pass, &self.painter.zebra) {
                let camera = &self.painter.camera;
                return Some(opaque(quantize(zebra.shade(self.base, camera.direction_to_view(normal), narrow(camera.to_view(world()))))));
            }
            let extra_roughness = if flat {
                0.
            } else {
                [fragment.weights_right, fragment.weights_down]
                    .map(|weights| sub(normal_at(weights), normal))
                    .iter()
                    .flatten()
                    .fold(0f32, |most, change| most.max(change.abs()))
            };
            let color = quantize(self.light.shade(self.base, normal, self.to_camera(world_or_zero(self.painter.camera.ortho, world)), extra_roughness));
            if flat && self.painter.camera.ortho {
                reusable = Some(color);
            }
            Some(opaque(color))
        });
    }

    fn outline(&self, canvas: &mut Canvas, corners: [Vertex; 3], paint: &Paint) {
        // Outlines are lines to the GPU, which draws them whichever way the triangle faces.
        let paint = Paint { depth_offset: [0., 0.], ..*paint };
        for (from, to) in [(0, 1), (1, 2), (2, 0)] {
            let (from, to) = (&corners[from], &corners[to]);
            self.painter.visible_segments(from.world, to.world, |a, b, middle| {
                let color = if self.pass == Pass::Back {
                    self.back
                } else {
                    let normal = norm(add(scale(from.normal, 1. - middle), scale(to.normal, middle)));
                    quantize(self.light.shade(self.base, normal, self.to_camera(lerp(from.world, to.world, middle)), 0.))
                };
                canvas.line(a, b, 1., true, color, &paint);
            });
        }
    }
}

/// Orthographic views look the same way everywhere, so the position is not worth working out.
fn world_or_zero(ortho: bool, world: impl Fn() -> V3) -> V3 {
    if ortho { [0.; 3] } else { world() }
}
