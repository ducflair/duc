//! How to look at the model: the resolved view configuration thumbnails already use.

use serde::Deserialize;

use crate::math::{Bounds, D3};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub width: u32,
    pub height: u32,
    /// Crop to the drawn content, then fill `long_edge` with it.
    pub trim: bool,
    pub trim_padding: f64,
    pub long_edge: u32,
    pub camera: CameraView,
    /// Use the camera exactly as given instead of only its direction.
    pub explicit_camera: bool,
    pub display: Display,
    pub material: Material,
    pub clipping: Clipping,
    pub explode: Explode,
    pub zebra: ZebraView,
    pub studio: StudioView,
}

#[derive(Deserialize)]
pub struct CameraView {
    pub position: D3,
    pub target: D3,
    pub ortho: bool,
    pub zoom: f64,
    pub up: Up,
}

#[derive(Deserialize, Clone, Copy, PartialEq)]
pub enum Up {
    Y,
    Z,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Display {
    pub wireframe: bool,
    pub transparent: bool,
    pub black_edges: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Material {
    pub ambient_intensity: f32,
    pub direct_intensity: f32,
    pub metalness: f32,
    pub roughness: f32,
    pub edge_color: u32,
    pub default_opacity: f32,
}

#[derive(Deserialize)]
pub struct Clipping {
    pub x: ClipPlane,
    pub y: ClipPlane,
    pub z: ClipPlane,
    pub intersection: bool,
}

#[derive(Deserialize)]
pub struct ClipPlane {
    pub enabled: bool,
    pub value: f32,
    /// Present when `value` is a percentage of the model's half size rather than a distance.
    pub normal: Option<[f32; 3]>,
}

#[derive(Deserialize)]
pub struct Explode {
    pub active: bool,
    pub value: f32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZebraView {
    pub active: bool,
    pub stripe_count: u32,
    pub stripe_direction: f32,
    pub color_scheme: String,
    pub opacity: f32,
    pub mapping_mode: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StudioView {
    pub active: bool,
    pub environment: String,
    pub env_intensity: f32,
    pub env_rotation: f32,
    pub tone_mapping: String,
    pub exposure: f32,
    pub shadow_intensity: f32,
    pub shadow_softness: f32,
    pub ao_intensity: f32,
    pub metalness: f32,
    pub roughness: f32,
    /// "triplanar" wraps pictures around parts even when they have texture coordinates.
    #[serde(default)]
    pub texture_mapping: String,
}

/// Section planes in world space: a point is cut away where `normal · p + offset` is negative.
pub struct Cut {
    pub planes: Vec<[f32; 4]>,
    /// Cut only where every plane agrees, instead of where any does.
    pub all: bool,
}

impl Clipping {
    pub fn cut(&self, model: Bounds) -> Cut {
        let (center, half) = (model.center(), model.half_extent());
        let mut planes = Vec::new();
        for (axis, plane) in [&self.x, &self.y, &self.z].into_iter().enumerate() {
            if !plane.enabled {
                continue;
            }
            let distance = if plane.normal.is_some() { plane.value.clamp(-100., 100.) / 100. * half[axis].max(1e-3) } else { plane.value };
            let mut equation = [0.0; 4];
            equation[axis] = -1.0;
            equation[3] = center[axis] + distance;
            planes.push(equation);
        }
        // Intersecting a single plane keeps the opposite side.
        if self.intersection && planes.len() == 1 {
            planes[0] = planes[0].map(|v| -v);
        }
        Cut { planes, all: self.intersection }
    }
}

impl Cut {
    pub fn is_active(&self) -> bool {
        !self.planes.is_empty()
    }

    fn distance(plane: &[f32; 4], p: [f32; 3]) -> f32 {
        p[0] * plane[0] + p[1] * plane[1] + p[2] * plane[2] + plane[3]
    }

    pub fn removes(&self, p: [f32; 3]) -> bool {
        let outside = |plane: &[f32; 4]| Cut::distance(plane, p) < 0.0;
        if self.all { self.planes.iter().all(outside) } else { self.planes.iter().any(outside) }
    }

    /// Calls `emit` with each surviving stretch of the segment, as fractions of its length.
    pub fn segments(&self, a: [f32; 3], b: [f32; 3], mut emit: impl FnMut(f32, f32)) {
        let mut stops = [0.0, 1.0, 1.0, 1.0, 1.0];
        let mut count = 1;
        for plane in &self.planes {
            let (from, to) = (Cut::distance(plane, a), Cut::distance(plane, b));
            if (from < 0.0) != (to < 0.0) {
                stops[count] = from / (from - to);
                count += 1;
            }
        }
        stops[1..count].sort_by(f32::total_cmp);
        for pair in stops[..=count].windows(2) {
            let middle = (pair[0] + pair[1]) / 2.;
            if pair[1] > pair[0] && !self.removes(crate::math::lerp(a, b, middle)) {
                emit(pair[0], pair[1]);
            }
        }
    }
}
