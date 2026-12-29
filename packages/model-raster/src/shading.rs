//! Surface colors. The formulas and the lookup table follow three.js r186 `MeshStandardMaterial`
//! (MIT License, Copyright 2010-2026 three.js authors) lit by one ambient and one directional light,
//! and three-cad-viewer's zebra shader (MIT License, Copyright Bernhard Walter).

use std::f32::consts::{FRAC_1_PI, PI};

use crate::math::{add, dot, norm, scale, sub, V3};
use crate::view::{Material, ZebraView};

const LUT_SIDE: usize = 16;
const LUT_TEXT: &str = include_str!("dfg_lut.txt");

pub fn hex_to_srgb(color: u32) -> V3 {
    [color >> 16 & 255, color >> 8 & 255, color & 255].map(|channel| channel as f32 / 255.)
}

pub fn srgb_to_linear(color: V3) -> V3 {
    color.map(|c| if c < 0.04045 { c * 0.0773993808 } else { (c * 0.9478672986 + 0.0521327014).powf(2.4) })
}

pub fn linear_to_srgb(color: V3) -> V3 {
    color.map(|c| if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(0.41666) - 0.055 })
}

pub fn quantize(color: V3) -> [u8; 3] {
    color.map(|c| (c.clamp(0., 1.) * 255. + 0.5) as u8)
}

pub struct Light {
    ambient: f32,
    direct: f32,
    /// Unit vector towards the light, which sits at the camera and shines at the world origin.
    direction: V3,
    metalness: f32,
    roughness: f32,
    reflectance: Reflectance,
}

/// Split-sum reflectance terms by roughness and viewing angle.
pub struct Reflectance(Vec<[f32; 2]>);

impl Reflectance {
    pub fn load() -> Reflectance {
        let half = |bits: u32| {
            let (exponent, mantissa) = ((bits >> 10 & 31) as i32, (bits & 1023) as f32);
            if exponent == 0 { mantissa * 2f32.powi(-24) } else { (1. + mantissa / 1024.) * 2f32.powi(exponent - 15) }
        };
        let values: Vec<f32> = LUT_TEXT.split_whitespace().map(|hex| half(u32::from_str_radix(hex, 16).unwrap())).collect();
        Reflectance(values.chunks_exact(2).map(|pair| [pair[0], pair[1]]).collect())
    }

    pub fn at(&self, roughness: f32, facing: f32) -> [f32; 2] {
        let last = LUT_SIDE - 1;
        let locate = |v: f32| (v * LUT_SIDE as f32 - 0.5).clamp(0., last as f32);
        let (x, y) = (locate(roughness), locate(facing));
        let (i, j) = (x as usize, y as usize);
        let (fx, fy) = (x - i as f32, y - j as f32);
        let at = |a: usize, b: usize| self.0[b.min(last) * LUT_SIDE + a.min(last)];
        let (a, b, c, d) = (at(i, j), at(i + 1, j), at(i, j + 1), at(i + 1, j + 1));
        [0, 1].map(|k| (a[k] * (1. - fx) + b[k] * fx) * (1. - fy) + (c[k] * (1. - fx) + d[k] * fx) * fy)
    }
}

/// How much a surface reflects at one viewing angle, for the reflectance it has head-on (`f0`) and
/// at a grazing angle (`f90`).
pub struct Scatter {
    /// Light reflected once.
    pub single: f32,
    /// Light reflected more than once inside the surface.
    pub multiple: f32,
}

impl Scatter {
    pub fn new(f0: f32, f90: f32, split: [f32; 2]) -> Scatter {
        let single = f0 * split[0] + f90 * split[1];
        let lost = 1. - (split[0] + split[1]);
        let average = f0 + (1. - f0) * 0.047619;
        Scatter { single, multiple: single * average / (1. - lost * average) * lost }
    }
}

impl Light {
    pub fn new(material: &Material, camera_position: V3) -> Light {
        Light {
            ambient: (PI * material.ambient_intensity).round(),
            direct: (PI * material.direct_intensity).round(),
            direction: norm(camera_position),
            metalness: material.metalness,
            roughness: material.roughness,
            reflectance: Reflectance::load(),
        }
    }

    /// Lit sRGB color of a point. `extra_roughness` softens highlights where the normal changes quickly.
    pub fn shade(&self, base: V3, normal: V3, to_camera: V3, extra_roughness: f32) -> V3 {
        let roughness = (self.roughness.max(0.0525) + extra_roughness).min(1.);
        let facing_light = dot(normal, self.direction).clamp(0., 1.);
        let facing_camera = dot(normal, to_camera).clamp(0., 1.);
        let split = self.reflectance.at(roughness, facing_camera);
        let single = split[0] + split[1];
        let halfway = norm(add(self.direction, to_camera));
        let normal_half = dot(normal, halfway).clamp(0., 1.);
        let view_half = dot(to_camera, halfway).clamp(0., 1.);

        let alpha2 = (roughness * roughness).powi(2);
        let visibility = 0.5
            / (facing_light * (alpha2 + (1. - alpha2) * facing_camera * facing_camera).sqrt()
                + facing_camera * (alpha2 + (1. - alpha2) * facing_light * facing_light).sqrt())
            .max(1e-6);
        let distribution = alpha2 / (PI * (normal_half * normal_half * (alpha2 - 1.) + 1.).powi(2));
        let fresnel = ((-5.55473 * view_half - 6.98316) * view_half).exp2();
        let dielectric_fresnel = 0.04 * (1. - fresnel) + fresnel;

        // Energy leaving a non-metal as single and repeated reflections, which diffuse light loses.
        let scatter = Scatter::new(0.04, 1., split);

        let irradiance = facing_light * self.direct;
        linear_to_srgb(base.map(|channel| {
            let f0 = 0.04 + (channel - 0.04) * self.metalness;
            let diffuse = channel * (1. - self.metalness) * FRAC_1_PI;
            let specular = irradiance * (f0 * (1. - fresnel) + fresnel) * visibility * distribution * (1. + f0 * (1. / single - 1.));
            let lit = specular
                + irradiance * diffuse * (1. - dielectric_fresnel)
                + self.ambient * diffuse * (1. - scatter.single - scatter.multiple);
            lit.clamp(0., 1.)
        }))
    }
}

/// Reflection stripes for judging surface curvature.
pub struct Zebra {
    direction: [f32; 2],
    stripes: Vec<V3>,
    opacity: f32,
    reflection: bool,
}

impl Zebra {
    pub fn new(view: &ZebraView) -> Result<Zebra, String> {
        let count = view.stripe_count.clamp(2, 50);
        // Odd counts start and end on a half stripe, which join when the pattern repeats.
        let divisions = if count % 2 == 1 { count - 1 } else { count };
        let stripe = |i: u32| match view.color_scheme.as_str() {
            "blackwhite" => Ok([(i % 2) as f32; 3]),
            "grayscale" => Ok([if i % 2 == 0 { 210. / 255. } else { 70. / 255. }; 3]),
            "colorful" => Ok(hue_to_rgb((i % divisions) as f32 / divisions as f32 * 360. + if i % 2 == 1 { 180. } else { 0. })),
            other => Err(format!("Zebra colors {other} are not supported")),
        };
        let angle = view.stripe_direction.to_radians();
        Ok(Zebra {
            direction: [angle.cos(), angle.sin()],
            stripes: (0..count).map(stripe).collect::<Result<_, _>>()?,
            opacity: view.opacity,
            reflection: view.mapping_mode != "normal",
        })
    }

    fn stripe(&self, v: f32) -> V3 {
        let count = self.stripes.len();
        // Canvas textures are stored bottom up.
        let position = 1. - (v - v.floor());
        let index = if count % 2 == 1 { position * (count - 1) as f32 + 0.5 } else { position * count as f32 };
        self.stripes[(index as usize).min(count - 1)]
    }

    /// `normal` and `position` are in view space.
    pub fn shade(&self, base: V3, normal: V3, position: V3) -> V3 {
        let along = |v: V3| v[0] * self.direction[0] + v[1] * self.direction[1];
        let incoming = norm(position);
        let pattern = if self.reflection {
            along(sub(incoming, scale(normal, 2. * dot(normal, incoming))))
        } else {
            along(incoming) * 2. + along(normal) * 0.5
        };
        crate::math::lerp(base, self.stripe(pattern * 1.5 + 0.5), self.opacity)
    }
}

fn hue_to_rgb(hue: f32) -> V3 {
    let sextant = hue.rem_euclid(360.) / 60.;
    [5., 3., 1.].map(|offset| {
        let k = (offset + sextant).rem_euclid(6.);
        1. - k.min(4. - k).clamp(0., 1.)
    })
}
