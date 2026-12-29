#![doc = include_str!("../README.md")]

mod camera;
mod canvas;
#[cfg(all(target_arch = "wasm32", feature = "ffi"))]
mod ffi;
mod images;
mod math;
mod motion;
mod normals;
mod payload;
mod render;
mod scene;
mod shading;
mod studio;
mod triangles;
mod view;

pub use render::Image;
pub use view::View;

/// Draws three-cad-viewer's geometry JSON. Animated models are drawn at rest. `panorama` is the Radiance
/// HDR file behind the view's Studio environment, when that is not the built-in room.
pub fn render(geometry: &[u8], view: &View, panorama: Option<&[u8]>) -> Result<Image, String> {
    let explode = view.explode.active.then(|| view.explode.value.clamp(0., 3.));
    render::render(scene::Scene::parse(geometry, explode)?, view, panorama)
}
