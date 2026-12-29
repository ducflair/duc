//! Soft shadows. As in three-cad-viewer (MIT License, Copyright Bernhard Walter), hard shadows on
//! the parts and on the floor are drawn separately at half size, then blurred across the screen.

use crate::camera::Camera;
use crate::math::{add, cross, dot, norm, scale, sub, Bounds, V3};
use crate::view::StudioView;

use super::depth::{across_surface, distance, pixel_noise, screen_depth, DepthMap};
use super::{Facing, Stage};

/// Texels across the shadow map, which spans twelve times the model.
const MAP_SIDE: f32 = 4096.;
const MAP_SPAN: f32 = 12.;
/// How much nearer to the light something must be to cast a shadow, relative to the model's size.
const BIAS: f32 = 0.0069;
const STRENGTH: f32 = 0.75;
/// Steps of postprocessing's largest Kawase blur (Zlib License, Copyright 2015-2026 Raoul van Rüschen).
const BLUR_STEPS: [f32; 10] = [0., 1., 2., 3., 4., 5., 7., 8., 9., 10.];

pub struct Shadows {
    on_parts: Mask,
    on_floor: Mask,
    strength: f32,
}

impl Shadows {
    /// `sun` points towards the light and `model` is what the viewer sizes the light and floor by.
    pub fn cast(stage: &Stage, camera: &Camera, sun: V3, model: Bounds, studio: &StudioView) -> Shadows {
        let size = model.half_extent().into_iter().fold(0f32, f32::max) * 2.;
        let map = ShadowMap::draw(stage, camera, sun, model.center(), size);
        let camera = camera.resized((camera.width / 2).max(1), (camera.height / 2).max(1));
        let (lens, width, height) = (camera.lens(), camera.width, camera.height);

        let mut surfaces = DepthMap::new(width, height);
        // Like the viewer, look past surfaces seen from behind.
        stage.each_visible(&camera, |surface, corners, _| {
            if surface.facing == Facing::Front {
                let placed = corners.map(|corner| screen_depth(&camera, &corner));
                surfaces.triangle(placed, |weights| surface.covers(&corners, across_surface(&camera, &placed, weights)), |_| {});
            }
        });
        let on_parts = Mask::new(width, height, |x, y| {
            let depth = surfaces.nearest[y * width + x];
            if depth == f32::INFINITY {
                return 0.;
            }
            map.shade(camera.from_view(lens.point(x as f32 + 0.5, y as f32 + 0.5, distance(camera.ortho, depth))), [x, y])
        });

        // The floor is a square around the origin that only shows from above.
        let (floor, reach) = (model.min[2] - size * 0.001, size * 3.);
        let on_floor = Mask::new(width, height, |x, y| {
            let at = |distance: f32| camera.from_view(lens.point(x as f32 + 0.5, y as f32 + 0.5, distance));
            let (from, to) = (at(lens.range[0]), at(lens.range[1]));
            if from[2] < floor || to[2] > floor || from[2] == to[2] {
                return 0.;
            }
            let point = add(from, scale(sub(to, from), (from[2] - floor) / (from[2] - to[2])));
            if point[0].abs() > reach || point[1].abs() > reach { 0. } else { map.shade(point, [x, y]) }
        });
        let softness = 0.05 + studio.shadow_softness.clamp(0., 1.) * 0.95;
        Shadows {
            on_parts: on_parts.blurred(softness),
            on_floor: on_floor.blurred(softness),
            strength: STRENGTH * studio.shadow_intensity.clamp(0., 1.),
        }
    }

    /// How much light is left on a part, at a position from 0 to 1 across the view.
    pub fn light_on_part(&self, at: [f32; 2]) -> f32 {
        1. - self.strength * self.on_parts.sample(at)
    }

    /// How dark the empty background is.
    pub fn on_background(&self, at: [f32; 2]) -> f32 {
        self.strength * self.on_parts.sample(at).max(self.on_floor.sample(at))
    }
}

/// Distances from the light, over just the region the model falls in.
struct ShadowMap {
    map: DepthMap,
    axes: [V3; 3],
    center: V3,
    corner: [f32; 2],
    texels: f32,
    bias: f32,
}

impl ShadowMap {
    fn draw(stage: &Stage, camera: &Camera, sun: V3, center: V3, size: f32) -> ShadowMap {
        let across = norm(cross(if sun[2].abs() < 0.9 { [0., 0., 1.] } else { [0., 1., 0.] }, sun));
        let axes = [across, cross(sun, across), sun];
        let texels = MAP_SIDE / (MAP_SPAN * size);
        let locate = |world: V3| {
            let offset = sub(world, center);
            [dot(offset, axes[0]) * texels, dot(offset, axes[1]) * texels, -dot(offset, axes[2])]
        };
        let mut bounds = Bounds::EMPTY;
        stage.each_triangle(camera, |_, corners| {
            let corners = corners.map(|corner| locate(corner.world));
            bounds = bounds.union(Bounds::of(corners.iter()));
        });
        let limit = MAP_SIDE / 2.;
        let corner = [0, 1].map(|k| (bounds.min[k] - 2.).max(-limit).floor());
        let sides = [0, 1].map(|k| ((bounds.max[k] + 2.).min(limit) - corner[k]).ceil().max(1.) as usize);
        let mut map = DepthMap::new(sides[0], sides[1]);
        stage.each_triangle(camera, |surface, vertices| {
            let corners = vertices.map(|vertex| {
                let at = locate(vertex.world);
                [at[0] - corner[0], at[1] - corner[1], at[2]]
            });
            let [a, b, c] = corners;
            let lit_side = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]) > 0.;
            // Shadows come from the side of a surface that is not drawn, which keeps them off itself.
            if lit_side != (surface.facing == Facing::Front) {
                map.triangle(corners, |weights| surface.covers(&vertices, weights), |_| {});
            }
        });
        ShadowMap { map, axes, center, corner, texels, bias: BIAS * size }
    }

    /// 0 in the light, 1 in full shadow.
    fn shade(&self, world: V3, pixel: [usize; 2]) -> f32 {
        const TAPS: usize = 5;
        let offset = sub(world, self.center);
        let (x, y) = (dot(offset, self.axes[0]) * self.texels - self.corner[0], dot(offset, self.axes[1]) * self.texels - self.corner[1]);
        let depth = -dot(offset, self.axes[2]) - self.bias;
        let lit = |x: f32, y: f32| {
            if x < 0. || y < 0. || x >= self.map.width as f32 || y >= self.map.height as f32 {
                return 1.;
            }
            f32::from(u8::from(depth <= self.map.nearest[y as usize * self.map.width + x as usize]))
        };
        let turn = pixel_noise(pixel[0] as f32 + 0.5, pixel[1] as f32 + 0.5) * std::f32::consts::TAU;
        let total: f32 = (0..TAPS)
            .map(|tap| {
                let radius = ((tap as f32 + 0.5) / TAPS as f32).sqrt();
                let (sin, cos) = (tap as f32 * 2.399_963_1 + turn).sin_cos();
                let (x, y) = (x + cos * radius - 0.5, y + sin * radius - 0.5);
                let (x0, y0) = (x.floor(), y.floor());
                let (fx, fy) = (x - x0, y - y0);
                (lit(x0, y0) * (1. - fx) + lit(x0 + 1., y0) * fx) * (1. - fy) + (lit(x0, y0 + 1.) * (1. - fx) + lit(x0 + 1., y0 + 1.) * fx) * fy
            })
            .sum();
        1. - total / TAPS as f32
    }
}

struct Mask {
    width: usize,
    height: usize,
    values: Vec<f32>,
}

impl Mask {
    fn new(width: usize, height: usize, mut value: impl FnMut(usize, usize) -> f32) -> Mask {
        let mut values = Vec::with_capacity(width * height);
        for y in 0..height {
            values.extend((0..width).map(|x| value(x, y)));
        }
        Mask { width, height, values }
    }

    fn sample(&self, at: [f32; 2]) -> f32 {
        let place = |v: f32, side: usize| {
            let v = (v * side as f32 - 0.5).clamp(0., side as f32 - 1.);
            let first = v as usize;
            (first, (first + 1).min(side - 1), v - first as f32)
        };
        let ((x0, x1, fx), (y0, y1, fy)) = (place(at[0], self.width), place(at[1], self.height));
        let row = |y: usize| self.values[y * self.width + x0] * (1. - fx) + self.values[y * self.width + x1] * fx;
        row(y0) * (1. - fy) + row(y1) * fy
    }

    fn blurred(self, softness: f32) -> Mask {
        if self.values.iter().all(|value| *value == 0.) {
            return self;
        }
        let texel = [1. / self.width as f32, 1. / self.height as f32];
        let (width, height) = ((self.width / 2).max(1), (self.height / 2).max(1));
        BLUR_STEPS.iter().fold(self, |mask, step| {
            let [dx, dy] = texel.map(|size| size * (step + 0.5) * softness);
            Mask::new(width, height, |x, y| {
                let (u, v) = ((x as f32 + 0.5) / width as f32, (y as f32 + 0.5) / height as f32);
                (mask.sample([u - dx, v + dy]) + mask.sample([u + dx, v + dy]) + mask.sample([u + dx, v - dy]) + mask.sample([u - dx, v - dy])) / 4.
            })
        })
    }
}
