//! Photographed surroundings as light: reads Radiance HDR panoramas, blurs them for rough surfaces
//! and finds the lamp or sun in them. The blur follows three.js r187 `PMREMGenerator` (MIT License,
//! Copyright 2010-2026 three.js authors) and the light search three-cad-viewer's (MIT License,
//! Copyright Bernhard Walter).

use std::cell::OnceCell;
use std::f32::consts::{PI, TAU};

use crate::math::{add, cross, dot, norm, scale, V3};

use super::cube::CubeMap;

const BRIGHTEST: f32 = 65504.;
const SMALLEST_SIDE: usize = 256;
/// Largest face size of the levels blurred by weighing every direction instead of sampling some.
const INTEGRATION_SIDE: usize = 16;
const INTEGRATED_LEVELS: usize = 3;

pub struct Panorama {
    width: usize,
    height: usize,
    /// Rows from the zenith down.
    pixels: Vec<V3>,
}

impl Panorama {
    pub fn read(bytes: &[u8]) -> Option<Panorama> {
        let mut rest = bytes;
        let mut line = || {
            let end = rest.iter().position(|byte| *byte == b'\n')?;
            let (line, after) = (std::str::from_utf8(&rest[..end]).ok()?, &rest[end + 1..]);
            rest = after;
            Some(line.trim())
        };
        if !line()?.starts_with("#?") {
            return None;
        }
        while !line()?.is_empty() {}
        let size: Vec<&str> = line()?.split_whitespace().collect();
        let (height, width) = match size[..] {
            ["-Y", height, "+X", width] => (height.parse::<usize>().ok()?, width.parse::<usize>().ok()?),
            _ => return None,
        };
        if width == 0 || height == 0 || width > 16384 || height > 8192 {
            return None;
        }
        let mut pixels = Vec::with_capacity(width * height);
        for _ in 0..height {
            let row = read_row(&mut rest, width)?;
            pixels.extend(row.chunks_exact(4).map(|p| {
                let unit = 2f32.powi(i32::from(p[3]) - 128) / 255.;
                [p[0], p[1], p[2]].map(|v| (f32::from(v) * unit).min(BRIGHTEST))
            }));
        }
        Some(Panorama { width, height, pixels })
    }

    fn sample(&self, direction: V3) -> V3 {
        let u = direction[2].atan2(direction[0]) / TAU + 0.5;
        let v = 0.5 - direction[1].clamp(-1., 1.).asin() / PI;
        let (x, y) = (u * self.width as f32 - 0.5, (v * self.height as f32 - 0.5).clamp(0., self.height as f32 - 1.));
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let pixel = |x: f32, y: f32| self.pixels[(y as usize).min(self.height - 1) * self.width + (x as isize).rem_euclid(self.width as isize) as usize];
        let (a, b, c, d) = (pixel(x0, y0), pixel(x0 + 1., y0), pixel(x0, y0 + 1.), pixel(x0 + 1., y0 + 1.));
        std::array::from_fn(|k| (a[k] * (1. - fx) + b[k] * fx) * (1. - fy) + (c[k] * (1. - fx) + d[k] * fx) * fy)
    }

    /// Direction of the brightest spot, or `None` when nothing stands out.
    pub fn brightest(&self) -> Option<V3> {
        const WIDTH: usize = 128;
        const HEIGHT: usize = 64;
        let mut grid = vec![(0f32, 0f32); WIDTH * HEIGHT];
        for y in 0..self.height {
            let row = (y * HEIGHT / self.height).min(HEIGHT - 1);
            // Rows near the poles cover less of the sky.
            let weight = ((0.5 - y as f32 / self.height as f32) * PI).cos();
            for x in 0..self.width {
                let cell = &mut grid[row * WIDTH + (x * WIDTH / self.width).min(WIDTH - 1)];
                cell.0 += dot(self.pixels[y * self.width + x], [0.2126, 0.7152, 0.0722]) * weight;
                cell.1 += weight;
            }
        }
        let grid: Vec<f32> = grid.into_iter().map(|(total, weight)| if weight > 0. { total / weight } else { 0. }).collect();
        let mut lit: Vec<f32> = grid.iter().copied().filter(|value| *value > 0.).collect();
        lit.sort_by(f32::total_cmp);
        let threshold = lit.get(lit.len() / 2)? * 10.;
        let mut open: Vec<bool> = grid.iter().map(|value| *value >= threshold).collect();
        let mut best = (0., [0.; 2]);
        for start in 0..grid.len() {
            let (mut total, mut middle, mut queue) = (0., [0.; 2], vec![start]);
            while let Some(cell) = queue.pop() {
                if !std::mem::take(&mut open[cell]) {
                    continue;
                }
                let (x, y) = (cell % WIDTH, cell / WIDTH);
                total += grid[cell];
                middle = [middle[0] + x as f32 * grid[cell], middle[1] + y as f32 * grid[cell]];
                queue.extend([y * WIDTH + (x + 1) % WIDTH, y * WIDTH + (x + WIDTH - 1) % WIDTH]);
                if y > 0 {
                    queue.push(cell - WIDTH);
                }
                if y + 1 < HEIGHT {
                    queue.push(cell + WIDTH);
                }
            }
            if total > best.0 {
                best = (total, middle);
            }
        }
        let (total, middle) = best;
        (total > 0.).then(|| {
            let around = (middle[0] / total / WIDTH as f32 - 0.5) * TAU;
            let height = (0.5 - middle[1] / total / HEIGHT as f32) * PI;
            [around.cos() * height.cos(), height.sin(), around.sin() * height.cos()]
        })
    }
}

fn read_row(rest: &mut &[u8], width: usize) -> Option<Vec<u8>> {
    let mut row = vec![0; width * 4];
    let is_packed = matches!(rest, [2, 2, high, low, ..] if *high < 128 && usize::from(*high) << 8 | usize::from(*low) == width);
    if !is_packed || !(8..32768).contains(&width) {
        row.copy_from_slice(rest.get(..width * 4)?);
        *rest = &rest[width * 4..];
        return Some(row);
    }
    let mut bytes = rest[4..].iter();
    for channel in 0..4 {
        let mut x = 0;
        while x < width {
            let count = usize::from(*bytes.next()?);
            let (count, repeated) = if count > 128 { (count - 128, Some(*bytes.next()?)) } else { (count, None) };
            if count == 0 || x + count > width {
                return None;
            }
            for _ in 0..count {
                row[x * 4 + channel] = match repeated {
                    Some(value) => value,
                    None => *bytes.next()?,
                };
                x += 1;
            }
        }
    }
    *rest = bytes.as_slice();
    Some(row)
}

/// A panorama blurred as far as surfaces of any roughness need, worked out on demand.
pub struct Sky {
    /// The surroundings themselves at falling resolution.
    source: Vec<CubeMap>,
    blurred: Vec<OnceCell<CubeMap>>,
}

impl Sky {
    pub fn new(panorama: &Panorama) -> Sky {
        let wanted = (panorama.width / 4).max(1);
        let size = (1usize << wanted.ilog2()).max(SMALLEST_SIDE);
        let quarter = 0.5 / size as f32;
        let mut source = vec![CubeMap::new(size, |direction| {
            // Four lookups per pixel keep small, bright lamps.
            let [u, v] = across(direction).map(|axis| scale(axis, quarter));
            let total = [(-1., -1.), (1., -1.), (-1., 1.), (1., 1.)]
                .map(|(a, b)| panorama.sample(norm(add(direction, add(scale(u, a), scale(v, b))))))
                .into_iter()
                .fold([0.; 3], add);
            scale(total, 0.25)
        })];
        while source[source.len() - 1].size > 1 {
            source.push(source[source.len() - 1].halved());
        }
        let blurred = (1..source.len() - 3).map(|_| OnceCell::new()).collect();
        Sky { source, blurred }
    }

    /// Light from `direction` blurred by `blur`, from 0 for a mirror to 1.
    pub fn from(&self, direction: V3, blur: f32) -> V3 {
        let level = blur.clamp(0., 1.) * self.blurred.len() as f32;
        let (sharper, rest) = (level as usize, level.fract());
        let sharp = self.level(sharper).sample(direction);
        if rest < 1e-3 {
            return sharp;
        }
        crate::math::lerp(sharp, self.level(sharper + 1).sample(direction), rest)
    }

    fn level(&self, level: usize) -> &CubeMap {
        if level == 0 {
            return &self.source[0];
        }
        self.blurred[level - 1].get_or_init(|| {
            let last = self.blurred.len();
            let roughness = 1. - (1. - level as f32 / last as f32).sqrt();
            let size = self.source[0].size >> level;
            if level + INTEGRATED_LEVELS > last {
                self.integrated(size, roughness)
            } else {
                self.sampled(size, roughness)
            }
        })
    }

    fn sampled(&self, size: usize, roughness: f32) -> CubeMap {
        // Larger levels are for polished surfaces, whose narrow reflections need fewer samples.
        let count = if size >= 128 { 64 } else { 256 };
        let alpha2 = roughness.powi(4);
        let samples: Vec<(V3, f32)> = (0..count)
            .filter_map(|i| {
                let along = i as f32 / count as f32;
                let turn = (i as u32).reverse_bits() as f32 / 4_294_967_296. * TAU;
                let inverse = 1. / (1. - along + alpha2 * along);
                let height = (1. - along - alpha2 * along) * inverse;
                let radius = 2. * roughness * roughness * (along * (1. - along)).sqrt() * inverse;
                let level = (alpha2 * inverse).log2() + (self.source[0].size as f32).log2() + 0.5 * (6. / (count as f32 * alpha2)).log2() + 0.5;
                (height > 0.).then(|| ([radius * turn.cos(), radius * turn.sin(), height], level.max(0.)))
            })
            .collect();
        let total: f32 = samples.iter().map(|(direction, _)| direction[2]).sum();
        CubeMap::new(size, |direction| {
            let normal = norm(direction);
            let [u, v] = across(normal);
            let light = samples.iter().fold([0.; 3], |light, (offset, level)| {
                let direction = add(add(scale(u, offset[0]), scale(v, offset[1])), scale(normal, offset[2]));
                add(light, scale(self.mirrored(direction, *level), offset[2]))
            });
            scale(light, 1. / total)
        })
    }

    fn mirrored(&self, direction: V3, level: f32) -> V3 {
        let level = level.min((self.source.len() - 1) as f32);
        let (sharper, rest) = (level as usize, level.fract());
        let sharp = self.source[sharper].sample(direction);
        if rest < 1e-3 { sharp } else { crate::math::lerp(sharp, self.source[sharper + 1].sample(direction), rest) }
    }

    fn integrated(&self, size: usize, roughness: f32) -> CubeMap {
        let alpha2 = roughness.powi(4);
        let source = self.source.iter().find(|level| level.size <= INTEGRATION_SIDE).unwrap();
        let mut index = 0;
        let mut directions = Vec::with_capacity(source.pixels.len());
        CubeMap::new(source.size, |direction| {
            let shrink = 1. / dot(direction, direction).sqrt();
            directions.push((scale(direction, shrink), shrink.powi(3), source.pixels[index]));
            index += 1;
            [0.; 3]
        });
        CubeMap::new(size, |direction| {
            let normal = norm(direction);
            let (light, total) = directions.iter().fold(([0.; 3], 0.), |(light, total), (direction, area, color)| {
                let height = dot(normal, *direction);
                if height <= 0. {
                    return (light, total);
                }
                let weight = height * area / (1. + alpha2 + (alpha2 - 1.) * height).powi(2);
                (add(light, scale(*color, weight)), total + weight)
            });
            scale(light, 1. / total)
        })
    }
}

/// Two directions at right angles to `direction` and to each other.
fn across(direction: V3) -> [V3; 2] {
    let up = if direction[2].abs() < 0.999 { [0., 0., 1.] } else { [1., 0., 0.] };
    let tangent = norm(cross(up, direction));
    [tangent, cross(norm(direction), tangent)]
}
