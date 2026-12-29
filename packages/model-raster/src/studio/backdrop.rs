//! What clear and translucent parts show behind them.

use super::light::Behind;

/// What there is where nothing was drawn: half-transparent white, already multiplied by its alpha.
const EMPTY: [f32; 4] = [0.5; 4];

/// The solid parts in linear light, softened step by step for rough glass.
pub struct Backdrop {
    levels: Vec<Level>,
}

struct Level {
    width: usize,
    height: usize,
    pixels: Vec<[f32; 4]>,
}

impl Backdrop {
    pub fn new(width: usize, height: usize) -> Backdrop {
        Backdrop { levels: vec![Level { width, height, pixels: vec![EMPTY; width * height] }] }
    }

    pub fn put(&mut self, [x, y]: [usize; 2], [r, g, b]: [f32; 3]) {
        let level = &mut self.levels[0];
        level.pixels[y * level.width + x] = [r, g, b, 1.];
    }

    /// Works out the softer levels, once everything solid is in.
    pub fn soften(&mut self) {
        while let Some(from) = self.levels.last().filter(|level| level.width > 1 || level.height > 1) {
            let (width, height) = ((from.width / 2).max(1), (from.height / 2).max(1));
            let mut pixels = Vec::with_capacity(width * height);
            for y in 0..height {
                for x in 0..width {
                    let around = [(0, 0), (1, 0), (0, 1), (1, 1)]
                        .map(|(dx, dy)| from.pixels[(y * 2 + dy).min(from.height - 1) * from.width + (x * 2 + dx).min(from.width - 1)]);
                    pixels.push(std::array::from_fn(|k| around.iter().map(|pixel| pixel[k]).sum::<f32>() / 4.));
                }
            }
            self.levels.push(Level { width, height, pixels });
        }
    }

    /// The backdrop at a position in pixels. `blur` counts halvings of the size.
    pub fn at(&self, [x, y]: [f32; 2], blur: f32) -> Behind {
        let blur = blur.clamp(0., (self.levels.len() - 1) as f32);
        let (sharper, rest) = (blur as usize, blur.fract());
        let first = &self.levels[0];
        let at = [x / first.width as f32, y / first.height as f32];
        let mut color = if blur == 0. { first.linear(at) } else { self.level(sharper).smooth(at) };
        if rest > 0. {
            let soft = self.level(sharper + 1).smooth(at);
            color = std::array::from_fn(|k| color[k] * (1. - rest) + soft[k] * rest);
        }
        Behind { color: [color[0], color[1], color[2]], alpha: color[3] }
    }

    fn level(&self, level: usize) -> &Level {
        &self.levels[level.min(self.levels.len() - 1)]
    }
}

impl Level {
    fn pixel(&self, x: f32, y: f32) -> [f32; 4] {
        let index = |v: f32, side: usize| (v.max(0.) as usize).min(side - 1);
        self.pixels[index(y, self.height) * self.width + index(x, self.width)]
    }

    fn linear(&self, at: [f32; 2]) -> [f32; 4] {
        self.weighted(at, |t| [0., 1. - t, t, 0.])
    }

    /// Bicubic, so enlarged levels show no blocks.
    fn smooth(&self, at: [f32; 2]) -> [f32; 4] {
        self.weighted(at, |t| {
            let (t2, t3) = (t * t, t * t * t);
            [(1. - 3. * t + 3. * t2 - t3) / 6., (4. - 6. * t2 + 3. * t3) / 6., (1. + 3. * t + 3. * t2 - 3. * t3) / 6., t3 / 6.]
        })
    }

    fn weighted(&self, at: [f32; 2], weights: impl Fn(f32) -> [f32; 4]) -> [f32; 4] {
        let (x, y) = (at[0] * self.width as f32 - 0.5, at[1] * self.height as f32 - 0.5);
        let (x0, y0) = (x.floor(), y.floor());
        let (across, down) = (weights(x - x0), weights(y - y0));
        let mut total = [0.; 4];
        for (j, down) in down.into_iter().enumerate().filter(|(_, weight)| *weight != 0.) {
            for (i, across) in across.into_iter().enumerate().filter(|(_, weight)| *weight != 0.) {
                let pixel = self.pixel(x0 + i as f32 - 1., y0 + j as f32 - 1.);
                (0..4).for_each(|k| total[k] += pixel[k] * across * down);
            }
        }
        total
    }
}
