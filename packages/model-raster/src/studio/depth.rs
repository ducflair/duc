//! Which surface is nearest at every pixel, without colors or antialiasing.

use crate::camera::Camera;
use crate::math::V3;
use crate::triangles::Vertex;

pub struct DepthMap {
    pub width: usize,
    pub height: usize,
    /// Smaller is nearer; infinite where there is nothing.
    pub nearest: Vec<f32>,
}

impl DepthMap {
    pub fn new(width: usize, height: usize) -> DepthMap {
        DepthMap { width, height, nearest: vec![f32::INFINITY; width * height] }
    }

    /// Records a triangle given as pixels and depth, calling `won` for every pixel where it is
    /// nearest. `covers` gets the corner weights across the screen and tells holes apart.
    pub fn triangle(&mut self, corners: [V3; 3], mut covers: impl FnMut(V3) -> bool, mut won: impl FnMut(usize)) {
        let snap = |v: f32| (v * 256.).round() as i64;
        let p = corners.map(|c| [snap(c[0]), snap(c[1])]);
        let doubled = (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[1][1] - p[0][1]) * (p[2][0] - p[0][0]);
        if doubled == 0 {
            return;
        }
        let range = |k: usize, limit: usize| {
            let (low, high) = (p[0][k].min(p[1][k]).min(p[2][k]), p[0][k].max(p[1][k]).max(p[2][k]));
            ((low >> 8).max(0), ((high >> 8) + 1).min(limit as i64))
        };
        let ((x0, x1), (y0, y1)) = (range(0, self.width), range(1, self.height));
        let sign = doubled.signum();
        let edges = [(1, 2), (2, 0), (0, 1)].map(|(from, to)| {
            let (dx, dy) = ((p[to][0] - p[from][0]) * sign, (p[to][1] - p[from][1]) * sign);
            (-dy, dx, dy * p[from][0] - dx * p[from][1])
        });
        let inverse = 1. / doubled.abs() as f64;
        for y in y0..y1 {
            for x in x0..x1 {
                let weights = edges.map(|e| e.0 * (x * 256 + 128) + e.1 * (y * 256 + 128) + e.2);
                if weights[0] | weights[1] | weights[2] < 0 {
                    continue;
                }
                let depth = (0..3).map(|k| weights[k] as f64 * f64::from(corners[k][2])).sum::<f64>() * inverse;
                let pixel = y as usize * self.width + x as usize;
                if (depth as f32) < self.nearest[pixel] && covers(weights.map(|weight| (weight as f64 * inverse) as f32)) {
                    self.nearest[pixel] = depth as f32;
                    won(pixel);
                }
            }
        }
    }
}

/// A vertex as pixels and a depth that changes evenly across the screen.
pub fn screen_depth(camera: &Camera, vertex: &Vertex) -> V3 {
    let distance = -camera.to_view(vertex.world)[2];
    [vertex.screen[0], vertex.screen[1], if camera.ortho { distance } else { -1. / distance } as f32]
}

/// Turns corner weights across the screen into weights across the triangle itself.
pub fn across_surface(camera: &Camera, corners: &[V3; 3], weights: V3) -> V3 {
    if camera.ortho {
        return weights;
    }
    let nearness: V3 = std::array::from_fn(|k| weights[k] * corners[k][2]);
    let total = nearness[0] + nearness[1] + nearness[2];
    nearness.map(|v| v / total)
}

/// The distance along the view that `screen_depth` stands for.
pub fn distance(ortho: bool, depth: f32) -> f32 {
    if ortho { depth } else { -1. / depth }
}

/// Noise from 0 to 1 that differs between neighbouring pixels, so averaging a few evens it out.
pub fn pixel_noise(x: f32, y: f32) -> f32 {
    (52.982_918 * (0.06711056 * x + 0.00583715 * y).fract()).fract()
}
