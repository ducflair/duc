//! A multisampled color and depth buffer that triangles, lines and points are drawn into.

use crate::images::Spread;
use crate::math::V3;

/// Four samples per pixel, at the positions GPUs use.
const SAMPLES: usize = 4;
const SAMPLE_X: [f32; SAMPLES] = [0.375, 0.875, 0.125, 0.625];
const SAMPLE_Y: [f32; SAMPLES] = [0.125, 0.375, 0.625, 0.875];
/// Smallest depth step a GPU depth offset is counted in.
const DEPTH_UNIT: f32 = 1. / 16_777_216.;

/// How a shape lands on the canvas.
#[derive(Clone, Copy)]
pub struct Paint {
    pub alpha: f32,
    pub write_depth: bool,
    /// Depth pushed back per unit of slope, and in constant units.
    pub depth_offset: [f32; 2],
}

/// A triangle corner: position in pixels, depth, and 1/w.
pub type Corner = [f32; 4];

/// Premultiplied sRGB and alpha that replace what is below, for colors without `Paint::alpha`.
pub type Ink = [u8; 4];

pub fn opaque([red, green, blue]: [u8; 3]) -> Ink {
    [red, green, blue, 255]
}

/// The part of a triangle under the pixel being colored.
pub struct Fragment {
    pub pixel: [usize; 2],
    /// Perspective-correct corner weights at the pixel center, then one pixel right and one down.
    pub weights: V3,
    pub weights_right: V3,
    pub weights_down: V3,
}

impl Fragment {
    /// Where the pixel falls on a picture, given the picture positions of the triangle's corners.
    pub fn picture_position(&self, corners: &[[f32; 2]; 3]) -> ([f32; 2], Spread) {
        let at = |weights: V3| [0, 1].map(|k| (0..3).map(|i| corners[i][k] * weights[i]).sum::<f32>());
        let (here, right, down) = (at(self.weights), at(self.weights_right), at(self.weights_down));
        (here, Spread { right: [0, 1].map(|k| right[k] - here[k]), down: [0, 1].map(|k| down[k] - here[k]) })
    }
}

pub struct Canvas {
    pub width: usize,
    pub height: usize,
    color: Vec<[u8; 4]>,
    depth: Vec<f32>,
}

impl Canvas {
    pub fn new(width: usize, height: usize) -> Canvas {
        let samples = width * height * SAMPLES;
        Canvas { width, height, color: vec![[0; 4]; samples], depth: vec![1.; samples] }
    }

    fn put(&mut self, sample: usize, ink: Ink, depth: f32, paint: &Paint) {
        let target = &mut self.color[sample];
        if paint.alpha >= 1. {
            *target = ink;
        } else {
            let blend = |new: f32, old: u8| (new * paint.alpha + f32::from(old) * (1. - paint.alpha) + 0.5) as u8;
            *target = std::array::from_fn(|k| blend(f32::from(ink[k]), target[k]));
        }
        if paint.write_depth {
            self.depth[sample] = depth;
        }
    }

    /// Fills a triangle. `shade` colors each covered pixel once, or returns `None` to leave it out.
    pub fn triangle(&mut self, corners: [Corner; 3], paint: &Paint, mut shade: impl FnMut(&Fragment) -> Option<Ink>) {
        // Corners snap to 1/256 pixel and edges follow a top-left rule, so neighbours neither overlap nor leave gaps.
        let snap = |v: f32| (v * 256.).round() as i64;
        let p = corners.map(|c| [snap(c[0]), snap(c[1])]);
        let doubled = (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[1][1] - p[0][1]) * (p[2][0] - p[0][0]);
        if doubled == 0 {
            return;
        }
        let low = |k: usize| p[0][k].min(p[1][k]).min(p[2][k]) >> 8;
        let high = |k: usize, limit: usize| ((p[0][k].max(p[1][k]).max(p[2][k]) >> 8) + 1).clamp(0, limit as i64);
        let (x0, y0) = (low(0).max(0), low(1).max(0));
        let (x1, y1) = (high(0, self.width), high(1, self.height));
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let sign = doubled.signum();
        let edge = |from: usize, to: usize| {
            let (dx, dy) = ((p[to][0] - p[from][0]) * sign, (p[to][1] - p[from][1]) * sign);
            let bias = if dy < 0 || (dy == 0 && dx > 0) { 0 } else { -1 };
            (-dy, dx, dy * p[from][0] - dx * p[from][1], bias)
        };
        let edges = [edge(1, 2), edge(2, 0), edge(0, 1)];
        let step_x = edges.map(|e| e.0 * 256);
        let step_y = edges.map(|e| e.1 * 256);
        let sample_offsets: [[i64; 3]; SAMPLES] = std::array::from_fn(|s| {
            let (sx, sy) = ((SAMPLE_X[s] * 256.) as i64, (SAMPLE_Y[s] * 256.) as i64);
            edges.map(|e| e.0 * sx + e.1 * sy + e.3)
        });

        let furthest_offsets: [i64; 3] = std::array::from_fn(|k| sample_offsets.iter().map(|offsets| offsets[k]).max().unwrap());

        let inverse = 1. / doubled.abs() as f64;
        let slope = |steps: [i64; 3]| (0..3).map(|k| steps[k] as f64 * f64::from(corners[k][2])).sum::<f64>() * inverse;
        let (depth_x, depth_y) = (slope(step_x) as f32, slope(step_y) as f32);
        let offset = paint.depth_offset[0] * depth_x.abs().max(depth_y.abs()) + paint.depth_offset[1] * DEPTH_UNIT;
        let sample_steps: [[f32; 2]; SAMPLES] = std::array::from_fn(|s| [(SAMPLE_X[s] - 0.5) * depth_x, (SAMPLE_Y[s] - 0.5) * depth_y]);
        let half_step: [i64; 3] = std::array::from_fn(|k| (step_x[k] + step_y[k]) / 2);
        let perspective = corners.iter().any(|c| c[3] != 1.);
        let correct = |flat: V3| {
            if !perspective {
                return flat;
            }
            let weighted: V3 = std::array::from_fn(|k| flat[k] * corners[k][3]);
            let total = 1. / (weighted[0] + weighted[1] + weighted[2]);
            weighted.map(|v| v * total)
        };

        let mut row: [i64; 3] = std::array::from_fn(|k| edges[k].0 * (x0 << 8) + edges[k].1 * (y0 << 8) + edges[k].2);
        for y in y0..y1 {
            let (from, to) = row_span(row, step_x, furthest_offsets, x1 - x0);
            let mut at: [i64; 3] = std::array::from_fn(|k| row[k] + step_x[k] * from);
            for x in x0 + from..x0 + to {
                let mut covered = 0u8;
                for (s, offsets) in sample_offsets.iter().enumerate() {
                    if (at[0] + offsets[0]) | (at[1] + offsets[1]) | (at[2] + offsets[2]) >= 0 {
                        covered |= 1 << s;
                    }
                }
                if covered != 0 {
                    let flat: V3 = std::array::from_fn(|k| ((at[k] + half_step[k]) as f64 * inverse) as f32);
                    let center = flat[0] * corners[0][2] + flat[1] * corners[1][2] + flat[2] * corners[2][2];
                    let first = (y as usize * self.width + x as usize) * SAMPLES;
                    let depths = sample_steps.map(|step| center + step[0] + step[1] + offset);
                    for s in 0..SAMPLES {
                        if depths[s] > self.depth[first + s] || depths[s] < 0. {
                            covered &= !(1 << s);
                        }
                    }
                    if covered != 0 {
                        let shifted = |steps: [i64; 3]| correct(std::array::from_fn(|k| flat[k] + (steps[k] as f64 * inverse) as f32));
                        let fragment = Fragment { pixel: [x as usize, y as usize], weights: correct(flat), weights_right: shifted(step_x), weights_down: shifted(step_y) };
                        if let Some(ink) = shade(&fragment) {
                            for s in 0..SAMPLES {
                                if covered >> s & 1 == 1 {
                                    self.put(first + s, ink, depths[s], paint);
                                }
                            }
                        }
                    }
                }
                at = std::array::from_fn(|k| at[k] + step_x[k]);
            }
            row = std::array::from_fn(|k| row[k] + step_y[k]);
        }
    }

    /// Draws a straight line `width` pixels wide, with round ends unless it is `butt`.
    pub fn line(&mut self, a: Corner, b: Corner, width: f32, butt: bool, rgb: [u8; 3], paint: &Paint) {
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let length = (dx * dx + dy * dy).sqrt();
        if length.is_nan() || length <= 0. {
            return;
        }
        let half = width / 2.;
        let reach = half + 0.5;
        let cap = if butt { 0. } else { half };
        let (ux, uy) = (dx / length, dy / length);
        let slope = (b[2] - a[2]) / length;
        let offset = paint.depth_offset[0] * (slope * ux).abs().max((slope * uy).abs()) + paint.depth_offset[1] * DEPTH_UNIT;
        let y0 = (a[1].min(b[1]) - reach).floor().max(0.) as usize;
        let y1 = ((a[1].max(b[1]) + reach + 1.).max(0.) as usize).min(self.height);
        for y in y0..y1 {
            // Visit only the pixels this row of the line can touch.
            let (mut from, mut to) = (a[0].min(b[0]) - reach, a[0].max(b[0]) + reach);
            if dy.abs() > 1e-3 {
                let crossing = |row: f32| a[0] + (row - a[1]) * dx / dy;
                let (p, q) = (crossing(y as f32 - reach), crossing(y as f32 + 1. + reach));
                (from, to) = (from.max(p.min(q) - reach), to.min(p.max(q) + reach));
            }
            let x0 = from.floor().max(0.) as usize;
            let x1 = ((to + 1.).max(0.) as usize).min(self.width);
            for x in x0..x1 {
                let (cx, cy) = (x as f32 + 0.5 - a[0], y as f32 + 0.5 - a[1]);
                let (center_along, center_across) = (cx * ux + cy * uy, cx * uy - cy * ux);
                let outside_cap = |past: f32| past * past + center_across * center_across > half * half;
                let before_start = center_along < 0. && outside_cap(center_along);
                let after_end = center_along > length && outside_cap(center_along - length);
                for s in 0..SAMPLES {
                    let (qx, qy) = (cx + SAMPLE_X[s] - 0.5, cy + SAMPLE_Y[s] - 0.5);
                    let (along, across) = (qx * ux + qy * uy, qx * uy - qy * ux);
                    if across >= half || across < -half || along < -cap || along >= length + cap {
                        continue;
                    }
                    if (along < 0. && before_start) || (along >= length && after_end) {
                        continue;
                    }
                    let depth = a[2] + slope * along.clamp(0., length) + offset;
                    let sample = (y * self.width + x) * SAMPLES + s;
                    if depth >= 0. && depth <= self.depth[sample] {
                        self.put(sample, opaque(rgb), depth, paint);
                    }
                }
            }
        }
    }

    /// Draws a square marker `size` pixels wide.
    pub fn point(&mut self, at: Corner, size: f32, rgb: [u8; 3], paint: &Paint) {
        let range = |k: usize, limit: usize| {
            ((at[k] - size / 2.).floor().max(0.) as usize, ((at[k] + size / 2. + 1.).max(0.) as usize).min(limit))
        };
        let ((x0, x1), (y0, y1)) = (range(0, self.width), range(1, self.height));
        for y in y0..y1 {
            for x in x0..x1 {
                for s in 0..SAMPLES {
                    let inside = (x as f32 + SAMPLE_X[s] - at[0]).abs() < size / 2. && (y as f32 + SAMPLE_Y[s] - at[1]).abs() < size / 2.;
                    let sample = (y * self.width + x) * SAMPLES + s;
                    if inside && (0. ..=self.depth[sample]).contains(&at[2]) {
                        self.put(sample, opaque(rgb), at[2], paint);
                    }
                }
            }
        }
    }

    /// Puts black of the given alpha behind everything that does not cover the background.
    pub fn darken_background(&mut self, mut alpha: impl FnMut([usize; 2]) -> u8) {
        for (i, (samples, depths)) in self.color.chunks_exact_mut(SAMPLES).zip(self.depth.chunks_exact(SAMPLES)).enumerate() {
            if depths.contains(&1.) {
                let alpha = u32::from(alpha([i % self.width, i / self.width]));
                for (sample, _) in samples.iter_mut().zip(depths).filter(|(_, depth)| **depth == 1.) {
                    sample[3] += ((alpha * (255 - u32::from(sample[3])) + 127) / 255) as u8;
                }
            }
        }
    }

    /// Pixels with anything drawn in them, or `None` when the canvas is blank.
    pub fn drawn_area(&self) -> Option<crate::camera::Rect> {
        let (mut min, mut max) = ([self.width, self.height], [0, 0]);
        for (i, samples) in self.color.chunks_exact(SAMPLES).enumerate() {
            if samples.iter().map(|sample| u32::from(sample[3])).sum::<u32>() > 4 * SAMPLES as u32 {
                let at = [i % self.width, i / self.width];
                for k in 0..2 {
                    min[k] = min[k].min(at[k]);
                    max[k] = max[k].max(at[k] + 1);
                }
            }
        }
        (max[0] > 0).then(|| crate::camera::Rect { min: min.map(|v| v as f64), max: max.map(|v| v as f64) })
    }

    /// Averages the samples into straight-alpha RGBA.
    pub fn resolve(&self) -> Vec<u8> {
        let mut pixels = Vec::with_capacity(self.width * self.height * 4);
        for samples in self.color.chunks_exact(SAMPLES) {
            let sum: [u32; 4] = std::array::from_fn(|k| samples.iter().map(|sample| u32::from(sample[k])).sum());
            let alpha = sum[3];
            // Colors were blended onto transparent black, so they carry their coverage.
            let channel = |total: u32| if alpha == 0 { 0 } else { ((total * 255 + alpha / 2) / alpha).min(255) as u8 };
            pixels.extend([channel(sum[0]), channel(sum[1]), channel(sum[2]), ((alpha + SAMPLES as u32 / 2) / SAMPLES as u32) as u8]);
        }
        pixels
    }
}

/// The pixels of a row that can hold a covered sample. Narrow triangles are not worth narrowing further.
fn row_span(row: [i64; 3], step: [i64; 3], furthest: [i64; 3], width: i64) -> (i64, i64) {
    let (mut from, mut to) = (0, width);
    if width > 8 {
        for k in 0..3 {
            let value = row[k] + furthest[k];
            if step[k] > 0 {
                from = from.max((-value).div_euclid(step[k]));
            } else if value < 0 {
                return (0, 0);
            } else if step[k] < 0 {
                to = to.min(value / -step[k] + 1);
            }
        }
    }
    (from, to)
}
