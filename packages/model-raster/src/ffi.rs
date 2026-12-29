//! The WebAssembly interface: raw memory in, raw pixels out, and no imports. Hosts create one
//! instance per picture, so its memory is released with it.

use crate::{render, View};

#[repr(C)]
pub struct Output {
    ok: u32,
    width: u32,
    height: u32,
    /// Pixels, or the error text when `ok` is 0.
    data: *mut u8,
    length: usize,
}

#[no_mangle]
pub extern "C" fn allocate(length: usize) -> *mut u8 {
    Box::leak(vec![0u8; length].into_boxed_slice()).as_mut_ptr()
}

/// # Safety
/// The pointers must come from `allocate` with the same lengths. This call frees them. An empty
/// panorama means there is none.
#[no_mangle]
pub unsafe extern "C" fn draw(
    geometry: *mut u8,
    geometry_length: usize,
    view: *mut u8,
    view_length: usize,
    panorama: *mut u8,
    panorama_length: usize,
) -> *const Output {
    let geometry = Vec::from_raw_parts(geometry, geometry_length, geometry_length);
    let view = Vec::from_raw_parts(view, view_length, view_length);
    let panorama = Vec::from_raw_parts(panorama, panorama_length, panorama_length);
    let result = serde_json::from_slice::<View>(&view)
        .map_err(|error| format!("Invalid view: {error}"))
        .and_then(|view| render(&geometry, &view, (!panorama.is_empty()).then_some(&panorama)));
    let (ok, width, height, data) = match result {
        Ok(image) => (1, image.width as u32, image.height as u32, image.pixels),
        Err(message) => (0, 0, 0, message.into_bytes()),
    };
    let data = Box::leak(data.into_boxed_slice());
    Box::leak(Box::new(Output { ok, width, height, data: data.as_mut_ptr(), length: data.len() }))
}
