//! A small model and the default view, shared by the tests.
#![allow(dead_code)]

use model_raster::{render, Image, View};
use serde_json::{json, Value};

/// A 20 x 10 x 10 box standing on the origin, with outward normals and its twelve edges.
pub fn block(color: &str) -> Value {
    let size = [20., 10., 10.];
    let (mut vertices, mut normals, mut triangles, mut edges) = (vec![], vec![], vec![], vec![]);
    for axis in 0..3 {
        let (b, c) = ((axis + 1) % 3, (axis + 2) % 3);
        for side in [0., 1.] {
            let first = vertices.len() / 3;
            for (p, q) in [(0., 0.), (1., 0.), (1., 1.), (0., 1.)] {
                let mut corner = [0.; 3];
                (corner[axis], corner[b], corner[c]) = (side * size[axis], p * size[b], q * size[c]);
                vertices.extend(corner);
                let mut normal = [0.; 3];
                normal[axis] = side * 2. - 1.;
                normals.extend(normal);
            }
            let order = if side == 1. { [0, 1, 2, 0, 2, 3] } else { [0, 2, 1, 0, 3, 2] };
            triangles.extend(order.map(|i| first + i));
        }
        for (p, q) in [(0., 0.), (1., 0.), (0., 1.), (1., 1.)] {
            let mut from = [0.; 3];
            (from[b], from[c]) = (p * size[b], q * size[c]);
            let mut to = from;
            to[axis] = size[axis];
            edges.extend(from.into_iter().chain(to));
        }
    }
    json!({ "id": "/m/block", "name": "block", "type": "shapes", "subtype": "solid", "color": color, "alpha": 1.0,
        "state": [1, 1], "loc": [[0, 0, 0], [0, 0, 0, 1]],
        "shape": { "vertices": vertices, "normals": normals, "triangles": triangles, "edges": edges } })
}

pub fn model(parts: Vec<Value>) -> Value {
    json!({ "id": "/m", "name": "m", "loc": [[0, 0, 0], [0, 0, 0, 1]], "parts": parts })
}

pub fn view(changes: Value) -> View {
    let off = json!({ "enabled": false, "value": 0, "normal": null });
    let mut view = json!({
        "width": 400, "height": 300, "longEdge": 400, "trim": false, "trimPadding": 2, "explicitCamera": false,
        "camera": { "position": [0, -100, 0], "target": [0, 0, 0], "ortho": true, "zoom": 1, "up": "Z" },
        "display": { "wireframe": false, "transparent": false, "blackEdges": true },
        "material": { "ambientIntensity": 1, "directIntensity": 1.2, "metalness": 0.25, "roughness": 0.65, "edgeColor": 0x505050, "defaultOpacity": 1 },
        "clipping": { "x": off, "y": off, "z": off, "intersection": false },
        "explode": { "active": false, "value": 0 },
        "zebra": { "active": false, "stripeCount": 10, "stripeDirection": 0, "colorScheme": "blackwhite", "opacity": 0.8, "mappingMode": "reflection" },
        "studio": { "active": false, "environment": "studio", "envIntensity": 1, "envRotation": 0, "toneMapping": "neutral", "exposure": 1,
            "shadowIntensity": 0.5, "shadowSoftness": 0.2, "aoIntensity": 0.5, "metalness": 0, "roughness": 0.4 }
    });
    for (group, value) in changes.as_object().unwrap() {
        match value {
            Value::Object(fields) => fields.iter().for_each(|(key, value)| view[group][key] = value.clone()),
            _ => view[group] = value.clone(),
        }
    }
    serde_json::from_value(view).unwrap()
}

pub fn draw(payload: &Value, changes: Value) -> Result<Image, String> {
    render(payload.to_string().as_bytes(), &view(changes), None)
}

/// A PNG data URL, colored by column and row from the top left.
pub fn picture(width: u32, height: u32, color: impl Fn(u32, u32) -> [u8; 3]) -> String {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, width, height);
    encoder.set_color(png::ColorType::Rgb);
    let pixels: Vec<u8> = (0..height).flat_map(|y| (0..width).map(move |x| (x, y))).flat_map(|(x, y)| color(x, y)).collect();
    encoder.write_header().unwrap().write_image_data(&pixels).unwrap();
    format!("data:image/png;base64,{}", STANDARD.encode(bytes))
}

pub fn pixel(image: &Image, x: usize, y: usize) -> [u8; 4] {
    image.pixels[(y * image.width + x) * 4..][..4].try_into().unwrap()
}

/// Drawn area as left, top, right and bottom.
pub fn area(image: &Image) -> [usize; 4] {
    let mut area = [image.width, image.height, 0, 0];
    for y in 0..image.height {
        for x in 0..image.width {
            if pixel(image, x, y)[3] > 0 {
                area = [area[0].min(x), area[1].min(y), area[2].max(x + 1), area[3].max(y + 1)];
            }
        }
    }
    area
}
