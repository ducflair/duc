//! Light from every direction, stored as the six faces of a cube laid out as in OpenGL.

use crate::math::V3;

pub struct CubeMap {
    /// Pixels along a face.
    pub size: usize,
    pub pixels: Vec<V3>,
}

impl CubeMap {
    pub fn new(size: usize, mut color: impl FnMut(V3) -> V3) -> CubeMap {
        let place = |i: usize| (i as f32 + 0.5) / size as f32;
        let mut pixels = Vec::with_capacity(size * size * 6);
        for face in 0..6 {
            for y in 0..size {
                pixels.extend((0..size).map(|x| color(face_direction(face, place(x), place(y)))));
            }
        }
        CubeMap { size, pixels }
    }

    pub fn halved(&self) -> CubeMap {
        let size = self.size / 2;
        let mut pixels = Vec::with_capacity(size * size * 6);
        for face in 0..6 {
            for y in 0..size {
                for x in 0..size {
                    let first = (face * self.size + y * 2) * self.size + x * 2;
                    let around = [first, first + 1, first + self.size, first + self.size + 1].map(|i| self.pixels[i]);
                    pixels.push(std::array::from_fn(|k| around.iter().map(|pixel| pixel[k]).sum::<f32>() / 4.));
                }
            }
        }
        CubeMap { size, pixels }
    }

    /// Bilinear lookup that carries on across the edges of a face.
    pub fn sample(&self, direction: V3) -> V3 {
        let size = self.size as f32;
        let (face, s, t) = cube_face(direction);
        let (x, y) = (s * size - 0.5, t * size - 0.5);
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let last = size - 1.;
        let pixel = |x: f32, y: f32| {
            let (mut face, mut x, mut y) = (face, x, y);
            if x < 0. || y < 0. || x > last || y > last {
                let (other, s, t) = cube_face(face_direction(face, (x + 0.5) / size, (y + 0.5) / size));
                (face, x, y) = (other, (s * size).min(last), (t * size).min(last));
            }
            self.pixels[(face * self.size + y as usize) * self.size + x as usize]
        };
        let (a, b, c, d) = (pixel(x0, y0), pixel(x0 + 1., y0), pixel(x0, y0 + 1.), pixel(x0 + 1., y0 + 1.));
        std::array::from_fn(|k| (a[k] * (1. - fx) + b[k] * fx) * (1. - fy) + (c[k] * (1. - fx) + d[k] * fx) * fy)
    }
}

/// Cube face a direction points at, and where on it from 0 to 1.
fn cube_face([x, y, z]: V3) -> (usize, f32, f32) {
    let (ax, ay, az) = (x.abs(), y.abs(), z.abs());
    let (face, s, t, major) = if ax >= ay && ax >= az {
        if x > 0. { (0, -z, -y, ax) } else { (1, z, -y, ax) }
    } else if ay >= az {
        if y > 0. { (2, x, z, ay) } else { (3, x, -z, ay) }
    } else if z > 0. {
        (4, x, -y, az)
    } else {
        (5, -x, -y, az)
    };
    (face, (s / major + 1.) / 2., (t / major + 1.) / 2.)
}

fn face_direction(face: usize, s: f32, t: f32) -> V3 {
    let (p, q) = (s * 2. - 1., t * 2. - 1.);
    match face {
        0 => [1., -q, -p],
        1 => [-1., -q, p],
        2 => [p, 1., q],
        3 => [p, -1., -q],
        4 => [p, -q, 1.],
        _ => [-p, -q, -1.],
    }
}
