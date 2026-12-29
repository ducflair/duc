//! Darkening where surfaces meet. Follows N8AO (CC0, N8python) with the settings the viewer uses:
//! sixteen probes within two units of each visible point, two smoothing rounds, then a smooth
//! enlargement that respects surface edges.

use std::f32::consts::TAU;

use crate::camera::{Camera, Lens};
use crate::math::{add, cross, dot, norm, scale, sub, V3};

use super::depth::{distance, pixel_noise, DepthMap};
use super::Stage;

const RADIUS: f32 = 2.;
const FALLOFF: f32 = 0.5;
const PROBES: usize = 16;
const SMOOTHING_ROUNDS: usize = 2;
const SMOOTHING_PROBES: usize = 8;
const SMOOTHING_PIXELS: f32 = 6.;

pub struct Occlusion {
    lens: Lens,
    width: usize,
    height: usize,
    /// Distance along the view, infinite where there is nothing.
    distances: Vec<f32>,
    /// Surface directions in view space.
    normals: Vec<V3>,
    /// Share of open surroundings, from 0 to 1.
    open: Vec<f32>,
    intensity: f32,
}

impl Occlusion {
    /// `None` when the model is so large on the scale of the probes that nothing would show.
    pub fn gather(stage: &Stage, camera: &Camera, intensity: f32) -> Option<Occlusion> {
        let (lens, width, height) = (camera.lens(), camera.width, camera.height);
        let mut nearest = DepthMap::new(width, height);
        let mut normals = vec![[0.; 3]; width * height];
        stage.draw_depth(camera, &mut nearest, |pixel, normal| normals[pixel] = normal);
        let distances: Vec<f32> = nearest.nearest.iter().map(|depth| if *depth == f32::INFINITY { *depth } else { distance(camera.ortho, *depth) }).collect();
        let nearest_point = distances.iter().copied().fold(f32::INFINITY, f32::min);
        let radius_in_pixels = RADIUS / lens.step[1] / if camera.ortho { 1. } else { nearest_point };
        if radius_in_pixels < 1. {
            return None;
        }
        let mut occlusion = Occlusion { lens, width, height, distances, normals, open: Vec::new(), intensity };
        occlusion.open = occlusion.probe();
        for round in 0..SMOOTHING_ROUNDS {
            occlusion.open = occlusion.smooth(round);
        }
        occlusion.open.iter().any(|open| *open < 1.).then_some(occlusion)
    }

    fn position(&self, pixel: usize) -> V3 {
        self.lens.point((pixel % self.width) as f32 + 0.5, (pixel / self.width) as f32 + 0.5, self.distances[pixel])
    }

    fn pixel_at(&self, x: f32, y: f32) -> Option<usize> {
        (x >= 0. && y >= 0. && x < self.width as f32 && y < self.height as f32).then(|| y as usize * self.width + x as usize)
    }

    /// `value` for every pixel with something in it, and 1 elsewhere.
    fn map(&self, value: impl Fn(usize, V3) -> f32) -> Vec<f32> {
        (0..self.distances.len()).map(|pixel| if self.distances[pixel] == f32::INFINITY { 1. } else { value(pixel, self.position(pixel)) }).collect()
    }

    fn probe(&self) -> Vec<f32> {
        let directions: [V3; PROBES] = std::array::from_fn(|k| {
            let radius = ((k as f32 + 0.5) / PROBES as f32).sqrt();
            let (sin, cos) = (2.399963 * k as f32).sin_cos();
            [radius * cos, radius * sin, (1. - radius * radius).sqrt()]
        });
        let falloff = RADIUS * FALLOFF * 0.2;
        self.map(|pixel, position| {
            let normal = self.normals[pixel];
            let (x, y) = ((pixel % self.width) as f32, (pixel / self.width) as f32);
            let helper = if normal[1] > 0.99 { [1., 0., 0.] } else { [0., 1., 0.] };
            let tangent = norm(cross(helper, normal));
            let bitangent = cross(normal, tangent);
            let (sin, cos) = (pixel_noise(x, y) * TAU).sin_cos();
            let start = pixel_noise(x + 37., y + 17.);
            let (mut occluded, mut seen) = (0., 0f32);
            for (k, direction) in directions.iter().enumerate() {
                let reach = RADIUS * (start + k as f32 / PROBES as f32).fract();
                let (u, v) = (direction[0] * cos - direction[1] * sin, direction[0] * sin + direction[1] * cos);
                let along = add(add(scale(tangent, u), scale(bitangent, v)), scale(normal, direction[2]));
                let probe = add(position, scale(along, reach));
                if -probe[2] <= self.lens.range[0] || -probe[2] >= self.lens.range[1] {
                    continue;
                }
                let [probe_x, probe_y] = self.lens.pixel(probe);
                let Some(there) = self.pixel_at(probe_x, probe_y) else { continue };
                seen += 1.;
                let (dx, dy) = (x + 0.5 - probe_x.floor(), y + 0.5 - probe_y.floor());
                let in_front = -probe[2] - self.distances[there];
                if in_front > 0. && there != pixel && dx * dx + dy * dy >= 1. {
                    let t = (falloff / in_front).min(1.);
                    occluded += t * t * (3. - 2. * t);
                }
            }
            (1. - occluded / seen.max(1.)).clamp(0., 1.)
        })
    }

    fn smooth(&self, round: usize) -> Vec<f32> {
        let offsets: [[f32; 2]; SMOOTHING_PROBES] = std::array::from_fn(|k| {
            let (sin, cos) = (TAU * 11. / SMOOTHING_PROBES as f32 * k as f32).sin_cos();
            let radius = ((k + 1) as f32 / SMOOTHING_PROBES as f32).powf(0.75) * SMOOTHING_PIXELS;
            [cos * radius, sin * radius]
        });
        let sharpness = 1. / (RADIUS * FALLOFF * 0.2);
        self.map(|pixel, position| {
            let normal = self.normals[pixel];
            let (x, y) = ((pixel % self.width) as f32 + 0.5, (pixel / self.width) as f32 + 0.5);
            let (sin, cos) = (pixel_noise(x + 5.3 + 47. * round as f32, y + 11.9) * TAU).sin_cos();
            let (mut total, mut count) = (self.open[pixel], 1.);
            for [u, v] in offsets {
                let Some(there) = self.pixel_at(x + u * cos - v * sin, y + u * sin + v * cos) else { continue };
                let weight = self.likeness(there, position, normal, sharpness);
                total += self.open[there] * weight;
                count += weight;
            }
            total / count
        })
    }

    /// How much the surface at `pixel` belongs to the plane through `position`.
    fn likeness(&self, pixel: usize, position: V3, normal: V3, sharpness: f32) -> f32 {
        let alignment = dot(normal, self.normals[pixel]);
        if self.distances[pixel] == f32::INFINITY || alignment <= 0. {
            return 0.;
        }
        (-dot(sub(self.position(pixel), position), normal).abs() * sharpness).exp() * alignment
    }

    /// How much light is left at a point of a surface, all in view space, seen at pixel `at`.
    pub fn light(&self, at: [f32; 2], position: V3, normal: V3) -> f32 {
        let near = |side: usize, v: f32| (0..3).map(move |k| v.floor() + k as f32 - 1.).filter(move |v| *v >= 0. && *v < side as f32);
        let pixels = || near(self.height, at[1]).flat_map(move |y| near(self.width, at[0]).map(move |x| y as usize * self.width + x as usize));
        if pixels().all(|pixel| self.open[pixel] >= 1.) {
            return 1.;
        }
        let (mut total, mut count) = (0., 0.);
        for pixel in pixels() {
            let weight = self.likeness(pixel, position, normal, 1. / FALLOFF);
            total += self.open[pixel] * weight;
            count += weight;
        }
        let open = if count > 0. { total / count } else { self.pixel_at(at[0], at[1]).map_or(1., |pixel| self.open[pixel]) };
        open.powf(self.intensity)
    }
}
