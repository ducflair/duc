//! The studio's surroundings as light, and how surfaces reflect it. The formulas follow three.js
//! r187 `MeshPhysicalMaterial` (MIT License, Copyright 2010-2026 three.js authors).

use crate::math::{cross, dot, lerp, norm, scale, sub, V3};
use crate::shading::{Reflectance, Scatter};
use crate::view::{StudioView, Up};

use super::cube::CubeMap;
use super::material::Skin;
use super::sky::Sky;

/// Brightness of the room from every direction, blurred to several degrees. Baked from the viewer
/// by `scripts/studio-light/bake.ts`: half floats, six cube faces per level, sharpest level first.
const BAKED: &[u8] = include_bytes!("light.bin");
/// Each level's cube face size, and the viewer's blur level it stands for.
const LEVELS: [(usize, f32); 8] = [(128, 1.), (64, 2.), (64, 3.), (64, 4.), (64, 5.), (32, 6.), (16, 7.), (8, 8.)];
const SOFTEST: f32 = 8.;

/// The viewer draws nothing smoother than this.
const SMOOTHEST: f32 = 0.045;
const COAT_F0: f32 = 0.04;

pub enum Surroundings {
    Nothing,
    /// The viewer's built-in studio room, from its sharpest to its softest level.
    Room(Vec<CubeMap>),
    Sky(Box<Sky>),
}

impl Surroundings {
    pub fn room() -> Surroundings {
        let mut values = BAKED.chunks_exact(2).map(|bytes| half(u16::from_le_bytes([bytes[0], bytes[1]])));
        let level = |(size, _): &(usize, f32)| CubeMap { size: *size, pixels: values.by_ref().take(size * size * 6).map(|v| [v; 3]).collect() };
        Surroundings::Room(LEVELS.iter().map(level).collect())
    }

    /// `blur` goes from 0 to 1.
    fn from(&self, direction: V3, blur: f32) -> V3 {
        match self {
            Surroundings::Nothing => [0.; 3],
            Surroundings::Sky(sky) => sky.from(direction, blur),
            Surroundings::Room(levels) => {
                let blur = blur * SOFTEST;
                let next = LEVELS.iter().position(|(_, level)| *level >= blur).unwrap_or(LEVELS.len() - 1);
                let sharper = next.saturating_sub(1);
                let soft = levels[next].sample(direction);
                if next == sharper || blur >= LEVELS[next].1 {
                    return soft;
                }
                let share = ((blur - LEVELS[sharper].1) / (LEVELS[next].1 - LEVELS[sharper].1)).clamp(0., 1.);
                lerp(levels[sharper].sample(direction), soft, share)
            }
        }
    }
}

pub struct StudioLight {
    surroundings: Surroundings,
    reflectance: Reflectance,
    intensity: f32,
    /// World directions along the surroundings' axes.
    axes: [V3; 3],
}

/// What a clear part shows through it.
pub struct Behind {
    pub color: V3,
    pub alpha: f32,
}

impl StudioLight {
    pub fn new(surroundings: Surroundings, studio: &StudioView, up: Up) -> StudioLight {
        let (sin, cos) = studio.env_rotation.to_radians().sin_cos();
        StudioLight {
            surroundings,
            reflectance: Reflectance::load(),
            intensity: studio.env_intensity.clamp(0., 3.),
            axes: match up {
                Up::Z => [[cos, sin, 0.], [0., 0., 1.], [sin, -cos, 0.]],
                Up::Y => [[cos, 0., -sin], [0., 1., 0.], [sin, 0., cos]],
            },
        }
    }

    fn from(&self, direction: V3, blur: f32) -> V3 {
        scale(self.surroundings.from(self.axes.map(|axis| dot(axis, direction)), blur), self.intensity)
    }

    /// Light mirrored towards the camera.
    fn mirrored(&self, normal: V3, to_camera: V3, roughness: f32) -> V3 {
        let mirrored = sub(scale(normal, 2. * dot(normal, to_camera)), to_camera);
        self.from(norm(lerp(mirrored, normal, roughness.powi(4))), roughness * (2. - roughness))
    }

    /// Linear color, and alpha for clear parts. `extra_roughness` softens highlights where the
    /// surface turns quickly, and `behind` is asked with the roughness of a clear surface.
    pub fn shade(&self, skin: &Skin, to_camera: V3, extra_roughness: f32, behind: impl FnOnce(f32) -> Behind) -> (V3, f32) {
        let roughness = (skin.roughness.max(SMOOTHEST) + extra_roughness).min(1.);
        let facing = dot(skin.normal, to_camera).clamp(0., 1.);
        let split = self.reflectance.at(roughness, facing);
        let reflected = self.mirrored(self.leaning(skin, to_camera, roughness), to_camera, roughness);
        let ambient = self.from(skin.normal, 1.);
        let rest = 1. - skin.metalness;

        let mut diffuse = [0.; 3];
        let mut specular = [0.; 3];
        let mut through = [0.; 3];
        for k in 0..3 {
            let plain = Scatter::new(skin.f0[k], skin.f90, split);
            diffuse[k] = skin.color[k] * rest * (1. - plain.single - plain.multiple) * ambient[k];
            let (mut single, mut multiple) = (plain.single, plain.multiple);
            if skin.metalness > 0. {
                let metal = Scatter::new(skin.color[k], skin.f90, split);
                single = single * rest + metal.single * skin.metalness;
                multiple = multiple * rest + metal.multiple * skin.metalness;
            }
            specular[k] = reflected[k] * single + ambient[k] * multiple;
            through[k] = 1. - single;
        }
        let mut sheen = [0.; 3];
        if let Some((color, sheen_roughness)) = skin.sheen {
            let albedo = sheen_albedo(facing, sheen_roughness);
            let left = 1. - color[0].max(color[1]).max(color[2]) * albedo;
            (diffuse, specular) = (scale(diffuse, left), scale(specular, left));
            sheen = std::array::from_fn(|k| ambient[k] * color[k] * albedo);
        }
        let open = skin.open.unwrap_or(1.);
        if skin.open.is_some() {
            (diffuse, sheen) = (scale(diffuse, open), scale(sheen, open));
            let left = (facing + open).powf((-16. * roughness - 1.).exp2()) - 1. + open;
            specular = scale(specular, left.clamp(0., 1.));
        }
        let mut alpha = 1.;
        if skin.transmission > 0. {
            let behind = behind(roughness);
            let tint: V3 = std::array::from_fn(|k| skin.color[k] * rest * skin.absorbed[k]);
            let shown = std::array::from_fn(|k| through[k] * tint[k] * behind.color[k]);
            diffuse = lerp(diffuse, shown, skin.transmission);
            let shown_alpha = 1. - (1. - behind.alpha) * (tint[0] + tint[1] + tint[2]) / 3.;
            alpha += (shown_alpha - 1.) * skin.transmission;
        }
        let mut color: V3 = std::array::from_fn(|k| diffuse[k] + specular[k] + skin.glow[k] + sheen[k]);
        if let Some(coat) = &skin.coat {
            let roughness = (coat.roughness.max(SMOOTHEST) + extra_roughness).min(1.);
            let facing = dot(coat.normal, to_camera).clamp(0., 1.);
            let split = self.reflectance.at(roughness, facing);
            let shine = scale(self.mirrored(coat.normal, to_camera, roughness), (COAT_F0 * split[0] + split[1]) * open);
            let fresnel = ((-5.55473 * facing - 6.98316) * facing).exp2();
            let taken = COAT_F0 * (1. - fresnel) + fresnel;
            color = std::array::from_fn(|k| color[k] * (1. - coat.amount * taken) + shine[k] * coat.amount);
        }
        (color, alpha)
    }

    /// The normal reflections follow, which brushed surfaces bend across their grain.
    fn leaning(&self, skin: &Skin, to_camera: V3, roughness: f32) -> V3 {
        let Some((across, amount)) = skin.brushed else { return skin.normal };
        let bent = norm(cross(cross(across, to_camera), across));
        norm(lerp(bent, skin.normal, (1. - amount * (1. - roughness)).powi(4)))
    }
}

fn sheen_albedo(facing: f32, roughness: f32) -> f32 {
    let (squared, inverse) = (roughness * roughness, 1. / (roughness + 0.1));
    let a = -1.9362 + 1.0678 * roughness + 0.4573 * squared - 0.8469 * inverse;
    let b = -0.6014 + 0.5538 * roughness - 0.4670 * squared - 0.1255 * inverse;
    (a * facing + b).exp().clamp(0., 1.)
}

fn half(bits: u16) -> f32 {
    let (exponent, mantissa) = (i32::from(bits >> 10 & 31), f32::from(bits & 1023));
    if exponent == 0 { mantissa * 2f32.powi(-24) } else { (1. + mantissa / 1024.) * 2f32.powi(exponent - 15) }
}
