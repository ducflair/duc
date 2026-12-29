//! Small vector helpers. Geometry stays in `f32`, camera work in `f64`.

pub type V3 = [f32; 3];
pub type D3 = [f64; 3];

pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub fn scale(a: V3, k: f32) -> V3 {
    [a[0] * k, a[1] * k, a[2] * k]
}

pub fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

pub fn norm(a: V3) -> V3 {
    let length = dot(a, a).sqrt();
    if length > 0.0 { scale(a, 1.0 / length) } else { a }
}

pub fn lerp(a: V3, b: V3, t: f32) -> V3 {
    add(a, scale(sub(b, a), t))
}

/// Weighted sum of three vectors.
pub fn mix(weights: V3, a: V3, b: V3, c: V3) -> V3 {
    std::array::from_fn(|k| a[k] * weights[0] + b[k] * weights[1] + c[k] * weights[2])
}

pub fn ddot(a: D3, b: D3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn dcross(a: D3, b: D3) -> D3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

pub fn dnorm(a: D3) -> D3 {
    let length = ddot(a, a).sqrt();
    if length > 0.0 { a.map(|v| v / length) } else { a }
}

pub fn wide(a: V3) -> D3 {
    a.map(f64::from)
}

pub fn narrow(a: D3) -> V3 {
    a.map(|v| v as f32)
}

/// Row-major 3x4 rigid transform.
#[derive(Clone, Copy, Debug)]
pub struct Transform(pub [f64; 12]);

impl Transform {
    pub const IDENTITY: Transform = Transform([1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0.]);

    pub fn from_location(position: D3, [x, y, z, w]: [f64; 4]) -> Transform {
        Transform([
            1. - 2. * (y * y + z * z), 2. * (x * y - z * w), 2. * (x * z + y * w), position[0],
            2. * (x * y + z * w), 1. - 2. * (x * x + z * z), 2. * (y * z - x * w), position[1],
            2. * (x * z - y * w), 2. * (y * z + x * w), 1. - 2. * (x * x + y * y), position[2],
        ])
    }

    pub fn then(&self, inner: &Transform) -> Transform {
        let (a, b) = (&self.0, &inner.0);
        Transform(std::array::from_fn(|i| {
            let (row, col) = (i / 4 * 4, i % 4);
            a[row] * b[col] + a[row + 1] * b[4 + col] + a[row + 2] * b[8 + col] + if col == 3 { a[row + 3] } else { 0. }
        }))
    }

    pub fn translate(&mut self, by: V3) {
        for k in 0..3 {
            self.0[k * 4 + 3] += f64::from(by[k]);
        }
    }

    pub fn to_f32(self) -> [f32; 12] {
        self.0.map(|v| v as f32)
    }
}

pub fn rotate(m: &[f32; 12], p: V3) -> V3 {
    [
        m[0] * p[0] + m[1] * p[1] + m[2] * p[2],
        m[4] * p[0] + m[5] * p[1] + m[6] * p[2],
        m[8] * p[0] + m[9] * p[1] + m[10] * p[2],
    ]
}

/// Undoes `rotate`.
pub fn unrotate(m: &[f32; 12], p: V3) -> V3 {
    [
        m[0] * p[0] + m[4] * p[1] + m[8] * p[2],
        m[1] * p[0] + m[5] * p[1] + m[9] * p[2],
        m[2] * p[0] + m[6] * p[1] + m[10] * p[2],
    ]
}

pub fn transform(m: &[f32; 12], p: V3) -> V3 {
    add(rotate(m, p), [m[3], m[7], m[11]])
}

#[derive(Clone, Copy, Debug)]
pub struct Bounds {
    pub min: V3,
    pub max: V3,
}

impl Bounds {
    pub const EMPTY: Bounds = Bounds { min: [f32::INFINITY; 3], max: [f32::NEG_INFINITY; 3] };

    pub fn of<'a>(points: impl Iterator<Item = &'a V3>) -> Bounds {
        points.fold(Bounds::EMPTY, |bounds, point| bounds.union(Bounds { min: *point, max: *point }))
    }

    pub fn is_empty(&self) -> bool {
        self.min[0] > self.max[0]
    }

    pub fn union(self, other: Bounds) -> Bounds {
        Bounds {
            min: std::array::from_fn(|k| self.min[k].min(other.min[k])),
            max: std::array::from_fn(|k| self.max[k].max(other.max[k])),
        }
    }

    pub fn center(&self) -> V3 {
        std::array::from_fn(|k| (self.min[k] + self.max[k]) / 2.)
    }

    pub fn half_extent(&self) -> V3 {
        std::array::from_fn(|k| (self.max[k] - self.min[k]) / 2.)
    }

    pub fn corners(&self) -> [V3; 8] {
        std::array::from_fn(|i| std::array::from_fn(|k| if i >> k & 1 == 1 { self.max[k] } else { self.min[k] }))
    }

    pub fn transformed(&self, m: &[f32; 12]) -> Bounds {
        if self.is_empty() {
            return *self;
        }
        Bounds::of(self.corners().map(|corner| transform(m, corner)).iter())
    }
}
