//! Render materials: three-cad-viewer's named presets (MIT License, Copyright Bernhard Walter), the
//! model's own materials table, and what a material looks like at one point of a surface.

use std::collections::HashMap;
use std::rc::Rc;

use serde_json::Value;

use crate::canvas::Fragment;
use crate::images::{Edge, Picture, Spread};
use crate::math::{add, cross, dot, mix, norm, scale, sub, unrotate, V3};
use crate::scene::{Appearance, Mesh, Part};
use crate::shading::{hex_to_srgb, srgb_to_linear};
use crate::triangles::Vertex;
use crate::view::StudioView;

const HOLE_CUTOFF: f32 = 0.5;
/// Metalness and roughness of glossy plastic.
const DEFAULT_FINISH: (f32, f32) = (0., 0.4);

/// Pictures a material can use, in the order of `MAPS`.
#[derive(Clone, Copy)]
enum Map {
    Color,
    Metalness,
    Roughness,
    Normal,
    Emissive,
    Occlusion,
    Opacity,
    Coat,
    CoatRoughness,
    CoatNormal,
    Transmission,
    Thickness,
    SheenColor,
    SheenRoughness,
    SpecularIntensity,
    SpecularColor,
    Anisotropy,
}

/// Name in a full material, name in a changed preset, and whether the picture holds colors.
const MAPS: [(Map, &str, &str, bool); 17] = [
    (Map::Color, "color", "map", true),
    (Map::Metalness, "metalness", "metalnessMap", false),
    (Map::Roughness, "roughness", "roughnessMap", false),
    (Map::Normal, "normal", "normalMap", false),
    (Map::Emissive, "emissive", "emissiveMap", true),
    (Map::Occlusion, "ao", "aoMap", false),
    (Map::Opacity, "opacity", "", false),
    (Map::Coat, "clearcoat", "clearcoatMap", false),
    (Map::CoatRoughness, "clearcoatRoughness", "clearcoatRoughnessMap", false),
    (Map::CoatNormal, "clearcoatNormal", "clearcoatNormalMap", false),
    (Map::Transmission, "transmission", "transmissionMap", false),
    (Map::Thickness, "thickness", "thicknessMap", false),
    (Map::SheenColor, "sheenColor", "sheenColorMap", true),
    (Map::SheenRoughness, "sheenRoughness", "sheenRoughnessMap", false),
    (Map::SpecularIntensity, "specularIntensity", "specularIntensityMap", false),
    (Map::SpecularColor, "specularColor", "specularColorMap", true),
    (Map::Anisotropy, "anisotropy", "anisotropyMap", false),
];

type Preset = (&'static str, V3, f32, f32);

/// Name, sRGB color, metalness and roughness.
const PRESETS: [Preset; 29] = [
    ("chrome", [0.98, 0.98, 0.98], 1., 0.05),
    ("polished-steel", [0.91, 0.91, 0.92], 1., 0.1),
    ("polished-aluminum", [0.916, 0.923, 0.924], 1., 0.1),
    ("gold", [1., 0.93, 0.], 1., 0.1),
    ("copper", [0.98, 0.82, 0.76], 1., 0.15),
    ("brass", [0.95, 0.9, 0.7], 1., 0.15),
    ("stainless-steel", [0.91, 0.91, 0.92], 1., 0.4),
    ("brushed-aluminum", [0.916, 0.923, 0.924], 1., 0.35),
    ("cast-iron", [0.68, 0.68, 0.69], 0.9, 0.7),
    ("titanium", [0.81, 0.79, 0.77], 1., 0.45),
    ("galvanized", [0.88, 0.88, 0.9], 0.8, 0.5),
    ("plastic-glossy", [0.91, 0.91, 0.91], 0., 0.4),
    ("plastic-matte", [0.91, 0.91, 0.91], 0., 0.6),
    ("abs-black", [0.25, 0.25, 0.25], 0., 0.4),
    ("nylon", [0.95, 0.94, 0.92], 0., 0.55),
    ("acrylic-clear", [1., 1., 1.], 0., 0.),
    ("glass-clear", [1., 1., 1.], 0., 0.),
    ("glass-tinted", [0.8, 0.91, 0.95], 0., 0.),
    ("glass-frosted", [1., 1., 1.], 0., 0.3),
    ("rubber-black", [0.31, 0.31, 0.31], 0., 0.9),
    ("rubber-gray", [0.63, 0.63, 0.63], 0., 0.85),
    ("rubber-red", [0.85, 0.35, 0.35], 0., 0.8),
    ("paint-matte", [0.91, 0.91, 0.91], 0., 0.7),
    ("paint-glossy", [0.91, 0.91, 0.91], 0., 0.15),
    ("paint-metallic", [0.91, 0.91, 0.91], 0.5, 0.25),
    ("car-paint", [0.91, 0., 0.], 0.5, 0.2),
    ("ceramic-white", [0.98, 0.98, 0.97], 0., 0.1),
    ("carbon-fiber", [0.25, 0.25, 0.25], 0.3, 0.35),
    ("concrete", [0.83, 0.82, 0.8], 0., 0.85),
];

#[derive(Clone)]
pub struct Material {
    /// Linear, like every color here.
    color: V3,
    pub opacity: f32,
    metalness: f32,
    pub roughness: f32,
    pub ior: f32,
    pub dispersion: f32,
    specular_intensity: f32,
    specular_color: V3,
    emissive: V3,
    emissive_intensity: f32,
    /// Share of light passing through; 0 for solid parts.
    pub transmission: f32,
    thickness: f32,
    attenuation_color: V3,
    attenuation_distance: f32,
    coat: f32,
    coat_roughness: f32,
    sheen: f32,
    sheen_color: V3,
    sheen_roughness: f32,
    anisotropy: f32,
    anisotropy_rotation: f32,
    normal_scale: [f32; 2],
    coat_normal_scale: [f32; 2],
    occlusion_intensity: f32,
    /// Points less opaque than this are left out.
    cutoff: Option<f32>,
    /// Mixes with what is behind instead of covering it.
    pub blends: bool,
    pub double_sided: bool,
    pictures: [Option<Rc<Picture>>; MAPS.len()],
    repeat: [f32; 2],
    rotation: f32,
}

/// A material at one point.
pub struct Skin {
    pub color: V3,
    pub opacity: f32,
    pub metalness: f32,
    pub roughness: f32,
    /// Reflectance of the non-metallic share, head-on and at a grazing angle.
    pub f0: V3,
    pub f90: f32,
    pub glow: V3,
    pub transmission: f32,
    pub thickness: f32,
    /// Share of light left after passing through the material.
    pub absorbed: V3,
    /// Color and roughness of fabric-like fuzz.
    pub sheen: Option<(V3, f32)>,
    pub coat: Option<Coat>,
    /// Share of open surroundings painted into the material.
    pub open: Option<f32>,
    /// Direction across the grain, and how strong the grain is.
    pub brushed: Option<(V3, f32)>,
    pub normal: V3,
}

pub struct Coat {
    pub amount: f32,
    pub roughness: f32,
    pub normal: V3,
}

/// Places the pictures of a material around a part that has no texture coordinates.
pub struct Wrap {
    placement: [f32; 12],
    corner: V3,
    shrink: f32,
}

impl Wrap {
    pub fn new(part: &Part, mesh: &Mesh) -> Wrap {
        let size = mesh.face_bounds.half_extent().into_iter().fold(0f32, f32::max) * 2.;
        Wrap { placement: part.transform.to_f32(), corner: mesh.face_bounds.min, shrink: if size > 0. { 1. / size } else { 1. } }
    }

    fn locate(&self, world: V3) -> V3 {
        let m = &self.placement;
        scale(sub(unrotate(m, sub(world, [m[3], m[7], m[11]])), self.corner), self.shrink)
    }
}

/// The triangle being colored, and where on it.
pub struct Spot<'a> {
    pub corners: &'a [Vertex; 3],
    pub fragment: &'a Fragment,
    /// Unit vector on the side being drawn.
    pub normal: V3,
    pub from_behind: bool,
    /// Set when pictures are wrapped around the part instead of following texture coordinates.
    pub wrap: Option<&'a Wrap>,
}

/// Where a point falls on the material's pictures.
enum Position {
    Flat([f32; 2], Spread),
    /// Seen from three sides, with the share of each.
    Around([([f32; 2], Spread); 3], V3),
}

impl Position {
    fn look_up(&self, picture: &Picture) -> [f32; 4] {
        match self {
            Position::Flat(at, spread) => picture.sample(*at, spread),
            Position::Around(sides, shares) => {
                let mut total = [0.; 4];
                for ((at, spread), share) in sides.iter().zip(shares).filter(|(_, share)| **share > 1e-3) {
                    let color = picture.sample(*at, spread);
                    (0..4).for_each(|k| total[k] += color[k] * share);
                }
                total
            }
        }
    }
}

impl Material {
    fn plain(color: V3, opacity: f32) -> Material {
        Material {
            color,
            opacity,
            metalness: 0.,
            roughness: 1.,
            ior: 1.5,
            dispersion: 0.,
            specular_intensity: 1.,
            specular_color: [1.; 3],
            emissive: [0.; 3],
            emissive_intensity: 1.,
            transmission: 0.,
            thickness: 0.,
            attenuation_color: [1.; 3],
            attenuation_distance: f32::INFINITY,
            coat: 0.,
            coat_roughness: 0.,
            sheen: 0.,
            sheen_color: [0.; 3],
            sheen_roughness: 1.,
            anisotropy: 0.,
            anisotropy_rotation: 0.,
            normal_scale: [1.; 2],
            coat_normal_scale: [1.; 2],
            occlusion_intensity: 1.,
            cutoff: None,
            blends: false,
            double_sided: false,
            pictures: Default::default(),
            repeat: [1.; 2],
            rotation: 0.,
        }
    }

    /// `part_color` replaces the preset's own when given.
    fn preset(name: &str, part_color: Option<(V3, f32)>) -> Option<Material> {
        let (_, color, metalness, roughness) = PRESETS.iter().find(|preset| preset.0 == name)?;
        let (color, opacity) = part_color.unwrap_or((srgb_to_linear(*color), 1.));
        let mut material = Material { metalness: *metalness, roughness: *roughness, ..Material::plain(color, opacity) };
        match name {
            "brushed-aluminum" => material.anisotropy = 0.5,
            "carbon-fiber" => material.anisotropy = 0.3,
            "car-paint" => (material.coat, material.coat_roughness) = (1., 0.03),
            "acrylic-clear" => (material.transmission, material.ior) = (0.95, 1.49),
            "glass-clear" => (material.transmission, material.ior, material.thickness) = (1., 1.52, 2.),
            "glass-tinted" => (material.transmission, material.ior, material.thickness) = (0.9, 1.52, 3.),
            "glass-frosted" => (material.transmission, material.ior, material.thickness) = (0.85, 1.52, 2.),
            _ => {}
        }
        Some(material)
    }

    /// Takes over the settings shared by full materials and changed presets.
    fn change(&mut self, fields: &Value) {
        let number = |name: &str, target: &mut f32| {
            if let Some(value) = fields.get(name).and_then(Value::as_f64) {
                *target = value as f32;
            }
        };
        number("metalness", &mut self.metalness);
        number("roughness", &mut self.roughness);
        number("ior", &mut self.ior);
        number("dispersion", &mut self.dispersion);
        number("specularIntensity", &mut self.specular_intensity);
        number("emissiveIntensity", &mut self.emissive_intensity);
        number("transmission", &mut self.transmission);
        number("thickness", &mut self.thickness);
        number("attenuationDistance", &mut self.attenuation_distance);
        number("clearcoat", &mut self.coat);
        number("clearcoatRoughness", &mut self.coat_roughness);
        number("sheen", &mut self.sheen);
        number("sheenRoughness", &mut self.sheen_roughness);
        number("anisotropy", &mut self.anisotropy);
        number("anisotropyRotation", &mut self.anisotropy_rotation);
        number("aoMapIntensity", &mut self.occlusion_intensity);
        for (name, target) in [
            ("specularColor", &mut self.specular_color),
            ("emissive", &mut self.emissive),
            ("attenuationColor", &mut self.attenuation_color),
            ("sheenColor", &mut self.sheen_color),
        ] {
            if let Some([r, g, b]) = fields.get(name).and_then(numbers) {
                *target = [r, g, b];
            }
        }
        for (name, target) in [("normalScale", &mut self.normal_scale), ("clearcoatNormalScale", &mut self.coat_normal_scale)] {
            if let Some(pair) = fields.get(name).and_then(numbers) {
                *target = pair;
            }
        }
    }

    /// Settles whether the material covers, lets light through or mixes.
    fn settle(&mut self, blends: bool) {
        if self.transmission > 0. {
            (self.opacity, self.blends) = (1., false);
        } else {
            self.blends = blends;
        }
    }

    fn picture(&self, map: Map) -> Option<&Picture> {
        self.pictures[map as usize].as_deref()
    }

    pub fn has_pictures(&self) -> bool {
        self.pictures.iter().any(Option::is_some)
    }

    pub fn has_holes(&self) -> bool {
        self.cutoff.is_some()
    }

    /// Whether every point facing the same way looks the same.
    pub fn is_even(&self) -> bool {
        !self.has_pictures() && self.anisotropy <= 0.
    }

    fn position(&self, spot: &Spot) -> Position {
        let (sin, cos) = self.rotation.sin_cos();
        let Some(wrap) = spot.wrap else {
            let turned = |[u, v]: [f32; 2]| {
                let [sx, sy] = self.repeat;
                if self.rotation == 0. {
                    return [sx * u, sy * v];
                }
                let (u, v) = (u - 0.5, v - 0.5);
                [sx * (cos * u + sin * v) + 0.5, sy * (cos * v - sin * u) + 0.5]
            };
            let (at, spread) = spot.fragment.picture_position(&spot.corners.map(|corner| turned(corner.uv)));
            return Position::Flat(at, spread);
        };
        let [a, b, c] = spot.corners.map(|corner| wrap.locate(corner.world));
        let sides = [[1, 2], [0, 2], [0, 1]].map(|[across, up]| {
            let turned = |point: V3| {
                let (u, v) = (point[across] * self.repeat[0], point[up] * self.repeat[1]);
                [cos * u + sin * v, cos * v - sin * u]
            };
            spot.fragment.picture_position(&[turned(a), turned(b), turned(c)])
        });
        let shares = unrotate(&wrap.placement, spot.normal).map(|v| v.abs().powi(3));
        Position::Around(sides, scale(shares, 1. / (shares[0] + shares[1] + shares[2])))
    }

    /// Whether the material leaves this point out.
    pub fn is_hole(&self, spot: &Spot) -> bool {
        let Some(cutoff) = self.cutoff else { return false };
        let position = self.position(spot);
        let look_up = |map: Map, channel: usize| self.picture(map).map_or(1., |picture| position.look_up(picture)[channel]);
        self.opacity * look_up(Map::Color, 3) * look_up(Map::Opacity, 1) < cutoff
    }

    /// `None` where the material has a hole.
    pub fn at(&self, spot: &Spot) -> Option<Skin> {
        let position = self.has_pictures().then(|| self.position(spot));
        let look_up = |map: Map| Some(position.as_ref()?.look_up(self.picture(map)?));
        let channel = |map: Map, channel: usize| look_up(map).map_or(1., |color| color[channel]);
        let tinted = |color: V3, map: Map| look_up(map).map_or(color, |tint| std::array::from_fn(|k| color[k] * tint[k]));

        let painted = look_up(Map::Color);
        let color = painted.map_or(self.color, |tint| std::array::from_fn(|k| self.color[k] * tint[k]));
        let opacity = self.opacity * painted.map_or(1., |tint| tint[3]) * channel(Map::Opacity, 1);
        if self.cutoff.is_some_and(|cutoff| opacity < cutoff) {
            return None;
        }
        let metalness = self.metalness * channel(Map::Metalness, 2);
        let intensity = self.specular_intensity * channel(Map::SpecularIntensity, 3);
        let head_on = ((self.ior - 1.) / (self.ior + 1.)).powi(2);
        let thickness = self.thickness * channel(Map::Thickness, 1);
        Some(Skin {
            color,
            opacity,
            metalness,
            roughness: self.roughness * channel(Map::Roughness, 1),
            f0: tinted(self.specular_color, Map::SpecularColor).map(|v| (v * head_on).min(1.) * intensity),
            f90: intensity + (1. - intensity) * metalness,
            glow: tinted(scale(self.emissive, self.emissive_intensity), Map::Emissive),
            transmission: self.transmission * channel(Map::Transmission, 0),
            thickness,
            absorbed: self.attenuation_color.map(|v| if self.attenuation_distance.is_finite() { v.powf(thickness / self.attenuation_distance) } else { 1. }),
            sheen: (self.sheen > 0.).then(|| {
                let roughness = self.sheen_roughness.clamp(0.0001, 1.) * channel(Map::SheenRoughness, 3);
                (tinted(scale(self.sheen_color, self.sheen), Map::SheenColor), roughness)
            }),
            coat: (self.coat > 0.).then(|| Coat {
                amount: (self.coat * channel(Map::Coat, 0)).clamp(0., 1.),
                roughness: self.coat_roughness * channel(Map::CoatRoughness, 1),
                normal: self.bumped(spot, position.as_ref(), Map::CoatNormal, self.coat_normal_scale),
            }),
            open: look_up(Map::Occlusion).map(|color| (color[0] - 1.) * self.occlusion_intensity + 1.),
            brushed: self.brushed(spot, position.as_ref()),
            normal: self.bumped(spot, position.as_ref(), Map::Normal, self.normal_scale),
        })
    }

    fn bumped(&self, spot: &Spot, position: Option<&Position>, map: Map, strength: [f32; 2]) -> V3 {
        let (Some(position), Some(picture)) = (position, self.picture(map)) else { return spot.normal };
        let slope = |color: [f32; 4]| [(color[0] * 2. - 1.) * strength[0], (color[1] * 2. - 1.) * strength[1]];
        match (position, spot.wrap) {
            (Position::Around(sides, shares), Some(wrap)) => {
                let [x, y, z] = [0, 1, 2].map(|k| if shares[k] > 1e-3 { slope(picture.sample(sides[k].0, &sides[k].1)).map(|v| v * shares[k]) } else { [0.; 2] });
                let bump = [y[0] + z[0], x[0] + z[1], x[1] + y[1]];
                norm(add(spot.normal, crate::math::rotate(&wrap.placement, bump)))
            }
            _ => {
                let color = position.look_up(picture);
                let [x, y] = slope(color);
                let [tangent, bitangent] = self.grain(spot, true);
                norm(add(add(scale(tangent, x), scale(bitangent, y)), scale(spot.normal, color[2] * 2. - 1.)))
            }
        }
    }

    /// World directions in which texture coordinates grow, optionally as the pictures see them.
    fn grain(&self, spot: &Spot, turned: bool) -> [V3; 2] {
        let [a, b, c] = spot.corners;
        let (sin, cos) = if turned { self.rotation.sin_cos() } else { (0., 1.) };
        let [sx, sy] = if turned { self.repeat } else { [1.; 2] };
        let step = |to: &Vertex| {
            let (u, v) = (to.uv[0] - a.uv[0], to.uv[1] - a.uv[1]);
            [sx * (cos * u + sin * v), sy * (cos * v - sin * u)]
        };
        let (first, second) = (step(b), step(c));
        let (along, up) = (cross(sub(c.world, a.world), spot.normal), cross(spot.normal, sub(b.world, a.world)));
        let [tangent, bitangent] = [0, 1].map(|k| add(scale(along, first[k]), scale(up, second[k])));
        let longest = dot(tangent, tangent).max(dot(bitangent, bitangent));
        let size = if longest > 0. { 1. / longest.sqrt() } else { 0. };
        let size = if spot.from_behind && !self.double_sided { -size } else { size };
        [scale(tangent, size), scale(bitangent, size)]
    }

    fn brushed(&self, spot: &Spot, position: Option<&Position>) -> Option<(V3, f32)> {
        if self.anisotropy <= 0. || spot.wrap.is_some() {
            return None;
        }
        let (sin, cos) = self.anisotropy_rotation.sin_cos();
        let mut along = [self.anisotropy * cos, self.anisotropy * sin];
        if let Some(color) = self.picture(Map::Anisotropy).and_then(|picture| Some(position?.look_up(picture))) {
            let (x, y) = (color[0] * 2. - 1., color[1] * 2. - 1.);
            let size = color[2] / (x * x + y * y).sqrt().max(1e-6);
            along = [(along[0] * x - along[1] * y) * size, (along[1] * x + along[0] * y) * size];
        }
        let amount = (along[0] * along[0] + along[1] * along[1]).sqrt();
        let [tangent, bitangent] = self.grain(spot, self.picture(Map::Normal).is_some());
        let across = norm(sub(scale(bitangent, along[0]), scale(tangent, along[1])));
        (amount > 0. && across != [0.; 3]).then_some((across, amount.min(1.)))
    }
}

/// The model's materials, each read once.
pub struct Shelf<'a> {
    table: Option<&'a Value>,
    finish: (f32, f32),
    pictures: HashMap<(&'a str, bool), Option<Rc<Picture>>>,
    materials: HashMap<(Option<&'a str>, u32, u32), Rc<Material>>,
}

impl<'a> Shelf<'a> {
    pub fn new(table: Option<&'a Value>, studio: &StudioView) -> Shelf<'a> {
        let finish = (studio.metalness.clamp(0., 1.), studio.roughness.clamp(0., 1.));
        Shelf { table, finish, pictures: HashMap::new(), materials: HashMap::new() }
    }

    pub fn material(&mut self, part: &'a Part) -> Rc<Material> {
        let alpha = if let Appearance::Faces { alpha, .. } = part.appearance { alpha } else { 1. };
        let name = part.material.as_deref().filter(|name| !name.is_empty());
        let key = (name, part.color, alpha.to_bits());
        if let Some(material) = self.materials.get(&key) {
            return material.clone();
        }
        let color = srgb_to_linear(hex_to_srgb(part.color));
        let material = match name {
            // Parts whose material is unknown do not follow the finish either.
            Some(name) => self.named(name, color, alpha).unwrap_or_else(|| Shelf::unnamed(color, alpha, DEFAULT_FINISH)),
            None => Shelf::unnamed(color, alpha, self.finish),
        };
        self.materials.entry(key).or_insert(Rc::new(material)).clone()
    }

    /// Parts without a material are plastic or metal, or acrylic when translucent.
    fn unnamed(color: V3, alpha: f32, (metalness, roughness): (f32, f32)) -> Material {
        let plain = Material::plain(color, 1.);
        if alpha < 1. {
            Material { roughness: 0., ior: 1.49, transmission: 1. - alpha, ..plain }
        } else {
            Material { metalness, roughness, ..plain }
        }
    }

    fn named(&mut self, name: &str, color: V3, alpha: f32) -> Option<Material> {
        let Some(entry) = self.table.and_then(|table| table.get(name)) else {
            let mut material = Material::preset(name, None)?;
            material.settle(false);
            return Some(material);
        };
        if let Some(text) = entry.as_str() {
            let mut material = Material::preset(text.strip_prefix("builtin:")?, Some((color, alpha)))?;
            material.settle(alpha < 1.);
            return Some(material);
        }
        if let Some(values) = entry.get("values") {
            return Some(self.full(entry, values));
        }
        let own_color = entry.get("color").and_then(read_color);
        let mut material = Material::preset(entry.get("builtin")?.as_str()?, Some(own_color.unwrap_or((color, alpha))))?;
        material.change(entry);
        material.double_sided = entry.get("doubleSided").and_then(Value::as_bool).unwrap_or(false);
        let mode = entry.get("alphaMode").and_then(Value::as_str);
        match mode {
            Some("OPAQUE") => material.opacity = 1.,
            Some("MASK") => material.cutoff = Some(entry.get("alphaCutoff").and_then(Value::as_f64).unwrap_or(0.5) as f32),
            _ => {}
        }
        material.settle(mode == Some("BLEND") || (mode.is_none() && material.opacity < 1.));
        self.add_pictures(&mut material, entry, false);
        Some(material)
    }

    fn full(&mut self, entry: &'a Value, values: &Value) -> Material {
        let number = |name: &str| values.get(name).and_then(Value::as_f64).map(|value| value as f32);
        let color = values.get("color").and_then(read_color).map_or([1.; 3], |(color, _)| color);
        let mut material = Material::plain(color, number("opacity").unwrap_or(1.));
        material.change(values);
        material.settle(values.get("transparent").and_then(Value::as_bool) == Some(true) || material.opacity < 1.);
        material.cutoff = number("alphaTest").filter(|cutoff| *cutoff > 0.);
        material.double_sided = number("side") == Some(2.);
        material.repeat = entry.get("textureRepeat").and_then(numbers).unwrap_or([1.; 2]);
        material.rotation = entry.get("textureRotation").and_then(Value::as_f64).unwrap_or(0.) as f32;
        if let Some(textures) = entry.get("textures") {
            self.add_pictures(&mut material, textures, true);
        }
        if material.picture(Map::Opacity).is_some() {
            (material.cutoff, material.double_sided) = (Some(HOLE_CUTOFF), true);
        }
        material
    }

    /// Pictures that cannot be read are left out, as in the viewer.
    fn add_pictures(&mut self, material: &mut Material, sources: &'a Value, is_full: bool) {
        for (map, full_name, preset_name, is_color) in MAPS {
            let source = if is_full { sources.get(full_name) } else { sources.get(preset_name) };
            let source = source.or_else(|| if is_full && full_name == "ao" { sources.get("occlusion") } else { None });
            let Some(source) = source.and_then(Value::as_str).filter(|source| source.starts_with("data:")) else { continue };
            let picture = self.pictures.entry((source, is_color)).or_insert_with(|| Picture::from_base64(source, is_color, Edge::Repeat).ok().map(Rc::new));
            material.pictures[map as usize] = picture.clone();
        }
    }
}

/// Reads the first numbers of a list.
fn numbers<const N: usize>(value: &Value) -> Option<[f32; N]> {
    let list: Vec<f32> = value.as_array()?.iter().take(N).filter_map(|v| v.as_f64().map(|v| v as f32)).collect();
    list.try_into().ok()
}

/// Linear color and opacity from hex text or sRGB numbers.
fn read_color(value: &Value) -> Option<(V3, f32)> {
    if value.is_string() {
        return crate::scene::parse_color(value).ok().map(|color| (srgb_to_linear(hex_to_srgb(color)), 1.));
    }
    let opacity = value.get(3).and_then(Value::as_f64).unwrap_or(1.) as f32;
    numbers(value).map(|color| (srgb_to_linear(color), opacity))
}

/// Where in the world a fragment is.
pub fn world_at(corners: &[Vertex; 3], weights: V3) -> V3 {
    mix(weights, corners[0].world, corners[1].world, corners[2].world)
}
