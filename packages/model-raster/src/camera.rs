//! Camera placement and projection, matching how the viewer frames a model.

use crate::math::{add, dcross, ddot, dnorm, narrow, scale, wide, Bounds, D3, V3};
use crate::view::{Up, View};

const FIELD_OF_VIEW_DEGREES: f64 = 22.0;
/// Room left around the model when the camera frames it.
const FIT_PADDING: f64 = 1.08;

/// A rectangle in pixels of the current viewport.
#[derive(Clone, Copy, Debug)]
pub struct Rect {
    pub min: [f64; 2],
    pub max: [f64; 2],
}

#[derive(Clone)]
pub struct Camera {
    pub position: D3,
    /// Right, up and backward directions of the view.
    pub axes: [D3; 3],
    pub ortho: bool,
    /// View plane edges: distances for orthographic views, slopes for perspective ones.
    left: f64,
    right: f64,
    bottom: f64,
    top: f64,
    near: f64,
    far: f64,
    pub width: usize,
    pub height: usize,
}

impl Camera {
    pub fn new(view: &View, scene: Bounds, model: Bounds, width: usize, height: usize) -> Camera {
        let up = match view.camera.up {
            Up::Y => [0., 1., 0.],
            Up::Z => [0., 0., 1.],
        };
        if view.explicit_camera {
            return Camera::explicit(view, model, up, width, height);
        }
        let offset: D3 = std::array::from_fn(|k| view.camera.position[k] - view.camera.target[k]);
        let mut direction = dnorm(offset);
        if ddot(offset, offset) <= 1e-6 {
            direction = dnorm(if view.camera.up == Up::Y { [1., 1., 1.] } else { [1., -1., 1.] });
        }
        Camera::fit(scene, tilt_off_pole(direction, up), up, view.camera.ortho, width, height)
    }

    fn look_at(position: D3, target: D3, up: D3, ortho: bool, width: usize, height: usize) -> Camera {
        let z = dnorm(std::array::from_fn(|k| position[k] - target[k]));
        let x = dnorm(dcross(up, z));
        Camera {
            position, axes: [x, dcross(z, x), z], ortho,
            left: 0., right: 0., bottom: 0., top: 0., near: 0., far: 0., width, height,
        }
    }

    fn explicit(view: &View, model: Bounds, up: D3, width: usize, height: usize) -> Camera {
        let (center, half) = (wide(model.center()), wide(model.half_extent()));
        let radius = ddot(half, half).sqrt().max(ddot(center, center).sqrt());
        let target = view.camera.target;
        let offset: D3 = std::array::from_fn(|k| view.camera.position[k] - target[k]);
        let distance = ddot(offset, offset).sqrt();
        let direction = tilt_off_pole(dnorm(offset), up);
        let position = std::array::from_fn(|k| target[k] + direction[k] * distance);
        let mut camera = Camera::look_at(position, target, up, view.camera.ortho, width, height);
        let aspect = width as f64 / height as f64;
        let zoom = if view.camera.zoom > 0. { view.camera.zoom } else { 1. };
        let (half_width, half_height) = if camera.ortho {
            if aspect < 1. { (radius, radius / aspect) } else { (radius * aspect, radius) }
        } else {
            let slope = (FIELD_OF_VIEW_DEGREES.to_radians() / 2.).tan();
            (slope * aspect, slope)
        };
        camera.set_plane(0., 0., half_width / zoom, half_height / zoom);
        camera.near = (0.01 * radius).max(0.1);
        camera.far = 100. * radius;
        camera
    }

    fn fit(scene: Bounds, direction: D3, up: D3, ortho: bool, width: usize, height: usize) -> Camera {
        let center = wide(scene.center());
        let half = wide(scene.half_extent());
        let radius = ddot(half, half).sqrt();
        let aspect = width as f64 / height as f64;
        let corners = scene.corners();
        let at = |distance: f64| {
            Camera::look_at(std::array::from_fn(|k| center[k] + direction[k] * distance), center, up, ortho, width, height)
        };
        let extent = |camera: &Camera| {
            corners.iter().map(|corner| camera.to_view(*corner)).fold(([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]), |(low, high), p| {
                (std::array::from_fn(|k| low[k].min(p[k])), std::array::from_fn(|k| high[k].max(p[k])))
            })
        };
        let mut camera = at((radius * 4.).max(1.));
        let (mut low, mut high): (D3, D3) = extent(&camera);
        let (half_width, half_height) = ((high[0] - low[0]) / 2. * FIT_PADDING, (high[1] - low[1]) / 2. * FIT_PADDING);
        if ortho {
            let (half_width, half_height) = (half_width.max(1e-9), half_height.max(1e-9));
            let fitted_height = half_height.max(half_width / aspect);
            camera.set_plane((low[0] + high[0]) / 2., (low[1] + high[1]) / 2., fitted_height * aspect, fitted_height);
        } else {
            let slope = (FIELD_OF_VIEW_DEGREES.to_radians() / 2.).tan();
            camera = at((half_width / (slope * aspect)).max(half_height / slope).max(radius).max(1.));
            camera.set_plane(0., 0., slope * aspect, slope);
            (low, high) = extent(&camera);
        }
        let depth = (high[2] - low[2]).max(radius).max(1.);
        camera.near = (-high[2] - depth).max(0.001);
        camera.far = (-low[2] + depth).max(camera.near + 1.);
        camera
    }

    fn set_plane(&mut self, x: f64, y: f64, half_width: f64, half_height: f64) {
        (self.left, self.right, self.bottom, self.top) = (x - half_width, x + half_width, y - half_height, y + half_height);
    }

    /// Points the viewport at `rect` so its content fills `long_edge` pixels, padding included.
    pub fn frame(&mut self, rect: Rect, long_edge: f64, padding: f64) {
        let size = [0, 1].map(|k| (rect.max[k] - rect.min[k]).max(1e-3));
        let scale = (long_edge - 2. * padding).max(1.) / size[0].max(size[1]);
        let [width, height] = size.map(|side| (side * scale + 2. * padding).round().max(1.));
        let step_x = (self.right - self.left) / self.width as f64 / scale;
        let step_y = (self.top - self.bottom) / self.height as f64 / scale;
        self.left += (rect.min[0] * scale - (width - size[0] * scale) / 2.) * step_x;
        self.top -= (rect.min[1] * scale - (height - size[1] * scale) / 2.) * step_y;
        self.right = self.left + width * step_x;
        self.bottom = self.top - height * step_y;
        (self.width, self.height) = (width as usize, height as usize);
    }

    pub fn to_view(&self, point: V3) -> D3 {
        let offset: D3 = std::array::from_fn(|k| f64::from(point[k]) - self.position[k]);
        self.axes.map(|axis| ddot(offset, axis))
    }

    pub fn direction_to_view(&self, direction: V3) -> V3 {
        self.axes.map(|axis| ddot(wide(direction), axis) as f32)
    }

    /// Screen x and y in pixels, depth from 0 to 1, and 1/w for perspective-correct interpolation.
    pub fn project(&self, point: V3) -> [f32; 4] {
        let v = self.to_view(point);
        let (w, h) = (self.width as f64, self.height as f64);
        let inverse = if self.ortho { 1. } else { 1. / -v[2] };
        let depth = if self.ortho {
            (-v[2] - self.near) / (self.far - self.near)
        } else {
            self.far / (self.far - self.near) * (1. - self.near * inverse)
        };
        [
            ((v[0] * inverse - self.left) / (self.right - self.left) * w) as f32,
            ((self.top - v[1] * inverse) / (self.top - self.bottom) * h) as f32,
            depth as f32,
            inverse as f32,
        ]
    }

    /// The viewport area these points cover, or `None` when one is behind the camera or none is in view.
    pub fn area_of(&self, points: impl Iterator<Item = V3>) -> Option<Rect> {
        let (mut min, mut max) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for point in points {
            let screen = self.project(point);
            if screen[3] <= 0. {
                return None;
            }
            for k in 0..2 {
                min[k] = min[k].min(f64::from(screen[k]));
                max[k] = max[k].max(f64::from(screen[k]));
            }
        }
        let limit = [self.width as f64, self.height as f64];
        let (min, max): ([f64; 2], [f64; 2]) = (std::array::from_fn(|k| min[k].max(0.)), std::array::from_fn(|k| max[k].min(limit[k])));
        (max[0] >= min[0] && max[1] >= min[1]).then_some(Rect { min, max })
    }

    /// The same view drawn at another size.
    pub fn resized(&self, width: usize, height: usize) -> Camera {
        Camera { width, height, ..self.clone() }
    }

    pub fn lens(&self) -> Lens {
        let step = [(self.right - self.left) / self.width as f64, (self.top - self.bottom) / self.height as f64];
        Lens { ortho: self.ortho, corner: [self.left as f32, self.top as f32], step: step.map(|v| v as f32), range: [self.near as f32, self.far as f32] }
    }

    /// Where a point given in view space is in the world.
    pub fn from_view(&self, point: V3) -> V3 {
        let [x, y, z] = self.axes.map(narrow);
        add(narrow(self.position), add(add(scale(x, point[0]), scale(y, point[1])), scale(z, point[2])))
    }

    /// Signed distances to the near plane and to side planes well outside the picture. Clipping
    /// against them keeps projected coordinates finite when the camera is inside the model.
    pub fn guard_distances(&self, point: V3) -> [f64; 5] {
        const GUARD: f64 = 8.;
        let v = self.to_view(point);
        let w = if self.ortho { 1. } else { -v[2] };
        let (half_width, half_height) = ((self.right - self.left) / 2., (self.top - self.bottom) / 2.);
        let x = v[0] - (self.left + self.right) / 2. * w;
        let y = v[1] - (self.bottom + self.top) / 2. * w;
        [
            -v[2] - self.near,
            GUARD * half_width * w - x,
            GUARD * half_width * w + x,
            GUARD * half_height * w - y,
            GUARD * half_height * w + y,
        ]
    }
}

/// The projection alone, for converting between pixels and view space in bulk.
#[derive(Clone, Copy)]
pub struct Lens {
    pub ortho: bool,
    /// Top left corner and pixel size on the view plane, in the camera's units.
    corner: [f32; 2],
    pub step: [f32; 2],
    /// Nearest and farthest visible distance.
    pub range: [f32; 2],
}

impl Lens {
    /// The view-space point seen at a pixel position, at a distance along the view.
    pub fn point(&self, x: f32, y: f32, distance: f32) -> V3 {
        let reach = if self.ortho { 1. } else { distance };
        [(self.corner[0] + x * self.step[0]) * reach, (self.corner[1] - y * self.step[1]) * reach, -distance]
    }

    pub fn pixel(&self, point: V3) -> [f32; 2] {
        let shrink = if self.ortho { 1. } else { -1. / point[2] };
        [(point[0] * shrink - self.corner[0]) / self.step[0], (self.corner[1] - point[1] * shrink) / self.step[1]]
    }

    /// Scale and offset that turn this lens's pixels into those of another lens on the same camera.
    pub fn pixels_in(&self, other: &Lens) -> [[f32; 2]; 2] {
        let direction = [1., -1.];
        std::array::from_fn(|k| [self.step[k] / other.step[k], (self.corner[k] - other.corner[k]) * direction[k] / other.step[k]])
    }
}

/// Looking exactly along the up axis leaves the picture's rotation undefined. The viewer's
/// controls stop just short of it: seen from above the model's front faces the bottom of the
/// picture, and seen from below it faces the top.
fn tilt_off_pole(direction: D3, up: D3) -> D3 {
    let across = dcross(up, direction);
    if ddot(across, across) > 1e-12 {
        return direction;
    }
    let toward_viewer = if up[1] == 1. { [0., 0., 1.] } else { [0., -direction[2].signum(), 0.] };
    dnorm(std::array::from_fn(|k| direction[k] + toward_viewer[k] * 1e-5))
}
