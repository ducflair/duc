mod common;

use common::{area, block, draw, model, picture, pixel};
use serde_json::{json, Value};

#[test]
fn frames_the_model_and_leaves_the_background_transparent() {
    let image = draw(&model(vec![block("#804020")]), json!({})).unwrap();
    assert_eq!((image.width, image.height), (400, 300));
    assert_eq!(pixel(&image, 0, 0), [0; 4]);
    let [left, top, right, bottom] = area(&image);
    // 8% of room around a front that is twice as wide as it is tall.
    assert!((right - left).abs_diff(371) <= 2 && (bottom - top).abs_diff(186) <= 2, "{left} {top} {right} {bottom}");
    let [red, green, blue, alpha] = pixel(&image, 200, 150);
    assert!(alpha == 255 && red > green && green > blue);
}

#[test]
fn trimming_fills_the_requested_size_without_resampling() {
    let image = draw(&model(vec![block("#804020")]), json!({ "trim": true })).unwrap();
    assert_eq!((image.width, image.height), (400, 202));
    let [left, top, right, bottom] = area(&image);
    assert!(left <= 2 && top <= 2 && right >= 398 && bottom >= 200, "{left} {top} {right} {bottom}");
}

#[test]
fn trimming_follows_what_a_section_leaves() {
    let clip = json!({ "x": { "enabled": true, "value": -50, "normal": [-1, 0, 0] } });
    let image = draw(&model(vec![block("#804020")]), json!({ "trim": true, "clipping": clip })).unwrap();
    // A quarter of the length is left: 5 wide and 10 tall.
    assert_eq!(image.height, 400);
    assert!(image.width.abs_diff(202) <= 3, "{}", image.width);
}

#[test]
fn encoded_and_plain_arrays_draw_the_same_picture() {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let plain = block("#3366cc");
    let mut encoded = plain.clone();
    let list = |key: &str| plain["shape"][key].as_array().unwrap().clone();
    for key in ["vertices", "normals", "edges"] {
        let bytes: Vec<u8> = list(key).iter().flat_map(|v| (v.as_f64().unwrap() as f32).to_le_bytes()).collect();
        encoded["shape"][key] = json!({ "shape": [bytes.len() / 4], "dtype": "float32", "buffer": STANDARD.encode(bytes), "codec": "b64" });
    }
    let bytes: Vec<u8> = list("triangles").iter().flat_map(|v| (v.as_u64().unwrap() as u32).to_le_bytes()).collect();
    encoded["shape"]["triangles"] = json!({ "buffer": STANDARD.encode(bytes), "dtype": "uint32", "codec": "b64" });
    let shape = encoded["shape"].take();
    encoded["shape"] = json!({ "ref": 0 });
    let instanced = json!({ "instances": [shape], "shapes": model(vec![encoded]) });
    assert_eq!(draw(&model(vec![plain]), json!({})).unwrap().pixels, draw(&instanced, json!({})).unwrap().pixels);
}

#[test]
fn missing_normals_shade_like_supplied_ones() {
    let supplied = block("#3366cc");
    let mut missing = supplied.clone();
    missing["shape"]["normals"] = json!(vec![0; 72]);
    let iso = json!({ "camera": { "position": [100, -100, 100] } });
    assert_eq!(draw(&model(vec![supplied]), iso.clone()).unwrap().pixels, draw(&model(vec![missing]), iso).unwrap().pixels);
}

#[test]
fn nearer_parts_hide_farther_ones_in_any_order() {
    let mut behind = block("#0000ff");
    behind["loc"][0] = json!([0, 40, 0]);
    let front = block("#ff0000");
    for parts in [vec![behind.clone(), front.clone()], vec![front, behind]] {
        let [red, _, blue, _] = pixel(&draw(&model(parts), json!({})).unwrap(), 200, 150);
        assert!(red > blue);
    }
}

#[test]
fn hidden_parts_and_translucency_are_respected() {
    let mut hidden = block("#ff0000");
    hidden["state"] = json!([0, 0]);
    let mut glass = block("#00ff00");
    glass["alpha"] = json!(0.5);
    let image = draw(&model(vec![hidden, glass]), json!({})).unwrap();
    let [red, green, _, alpha] = pixel(&image, 200, 150);
    assert!(green > red && (120..=135).contains(&alpha), "{red} {green} {alpha}");
}

#[test]
fn a_camera_inside_the_model_still_draws_its_walls() {
    let mut room = block("#808080");
    room["renderback"] = json!(true);
    let camera = json!({ "position": [10, 5, 5], "target": [20, 5, 5], "ortho": false });
    let image = draw(&model(vec![room]), json!({ "camera": camera, "explicitCamera": true })).unwrap();
    assert!((0..300).all(|y| (0..400).all(|x| pixel(&image, x, y)[3] == 255)));
}

#[test]
fn exploded_parts_move_apart() {
    let mut other = block("#0000ff");
    other["loc"][0] = json!([20, 0, 0]);
    let parts = model(vec![block("#ff0000"), other]);
    let gaps = |changes| {
        let image = draw(&parts, changes).unwrap();
        (0..400).filter(|x| pixel(&image, *x, 150)[3] == 0).count()
    };
    let [left, _, right, _] = area(&draw(&parts, json!({})).unwrap());
    assert_eq!(gaps(json!({})), 400 - (right - left));
    assert!(gaps(json!({ "explode": { "active": true, "value": 1 } })) > 100);
}

/// A long base with a small block on it, named so tracks can find it.
fn two_parts(extra: Value) -> Value {
    let mut other = block("#0000ff");
    (other["id"], other["loc"][0]) = (json!("/m/other"), json!([0, 0, 10]));
    let mut payload = model(vec![block("#ff0000"), other]);
    extra.as_object().unwrap().iter().for_each(|(key, value)| payload[key] = value.clone());
    payload
}

/// Rows between the parts that show nothing.
fn gap(payload: &Value, strength: f64) -> usize {
    let image = draw(payload, json!({ "explode": { "active": true, "value": strength } })).unwrap();
    let [_, top, _, bottom] = area(&image);
    (top..bottom).filter(|y| pixel(&image, 200, *y)[3] == 0).count()
}

#[test]
fn a_models_own_explode_replaces_the_default_one() {
    let lifted = |explode: Value| two_parts(json!({ "explode": explode }));
    let tracks = lifted(json!([["/m/other", "tz", [0, 1], [0, 5]]]));
    let (whole, half, least) = (gap(&tracks, 3.), gap(&tracks, 1.5), gap(&tracks, 0.));
    assert!(whole > half && half > 20 && least == 0, "{whole} {half} {least}");
    let same = [
        lifted(json!({ "tracks": [{ "path": "/m/other", "action": "t", "times": [0, 2], "values": [[0, 0, 0], [0, 0, 5]] }] })),
        lifted(json!({ "directions": { "/m/other": [0, 0, 5] } })),
        lifted(json!({ "directions": [{ "path": "/m/other", "direction": [0, 0, 1], "distance": 5 }] })),
        two_parts(json!({ "metadata": { "explode": [["/m/other", "tz", [0, 1], [0, 5]]] } })),
    ];
    assert!(same.iter().all(|payload| gap(payload, 3.) == whole));
    // Tracks for unknown parts still mean the model decides itself, while broken ones do not count.
    assert_eq!(gap(&lifted(json!([["/m/gone", "tz", [0, 1], [0, 5]]])), 3.), 0);
    assert_eq!(gap(&lifted(json!([["/m/other", "tz", [1, 0], [0, 5]]])), 3.), gap(&two_parts(json!({})), 3.));
}

#[test]
fn ifc_models_explode_by_product_and_stay_together_otherwise() {
    let ifc = |explode: Value| {
        let mut payload = two_parts(json!({ "id": "ifc-model", "explode": explode }));
        payload["parts"][1]["ifc"] = json!({ "globalId": "SLAB", "expressID": 7 });
        payload
    };
    assert_eq!(gap(&ifc(json!(null)), 3.), 0);
    let moved = gap(&ifc(json!([["SLAB", "tz", [0, 1], [0, 5]]])), 3.);
    assert!(moved > 20 && gap(&ifc(json!([["7", "tz", [0, 1], [0, 5]]])), 3.) == moved);
}

#[test]
fn turning_tracks_turn_parts_around_their_own_origin() {
    let turned = |action: &str, value: Value, rest: Value| {
        let payload = two_parts(json!({ "explode": [["/m/other", action, [0, 1], [rest, value]]] }));
        draw(&payload, json!({ "explode": { "active": true, "value": 3 } })).unwrap().pixels
    };
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let by_angle = turned("ry", json!(-90), json!(0));
    assert!(by_angle != draw(&two_parts(json!({})), json!({})).unwrap().pixels);
    assert!(by_angle == turned("q", json!([0, -half, 0, half]), json!([0, 0, 0, 1])));
}

#[test]
fn animated_models_are_drawn_at_rest() {
    let animated = two_parts(json!({ "animation": [["/m/other", "tz", [0, 1], [3, 5]]] }));
    assert!(draw(&animated, json!({})).unwrap().pixels == draw(&two_parts(json!({})), json!({})).unwrap().pixels);
}

#[test]
fn image_faces_show_their_picture_from_both_sides() {
    let quarters = |x: u32, y: u32| [[[255, 0, 0], [0, 255, 0]], [[0, 0, 255], [255, 255, 255]]][y as usize / 8][x as usize / 8];
    let mut face = block("#ffffff");
    face["shape"] = json!({ "vertices": [-10, -5, 0, 10, -5, 0, 10, 5, 0, -10, 5, 0], "normals": [0, 0, 1, 0, 0, 1, 0, 0, 1, 0, 0, 1], "triangles": [0, 1, 2, 0, 2, 3] });
    face["state"] = json!([0, 0]);
    face["texture"] = json!({ "image": { "data": picture(16, 16, quarters), "format": "png" }, "width": 20, "height": 10 });
    let seen = |height: f64| {
        let camera = json!({ "camera": { "position": [0, -0.001, height], "up": "Y" } });
        let image = draw(&model(vec![face.clone()]), camera).unwrap();
        [(100, 100), (300, 100), (100, 200), (300, 200)].map(|(x, y)| pixel(&image, x, y))
    };
    let [red, green, blue, white] = [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255], [255; 4]];
    assert_eq!(seen(100.), [red, green, blue, white]);
    assert_eq!(seen(-100.), [green, red, white, blue]);
    face["texture"]["image"]["data"] = json!("broken");
    let image = draw(&model(vec![face]), json!({ "camera": { "position": [0, -0.001, 100], "up": "Y" } })).unwrap();
    assert_eq!(pixel(&image, 100, 100), white);
}

#[test]
fn what_cannot_be_drawn_is_an_error() {
    for (payload, reason) in [
        (json!({ "format": "GDS", "shapes": {} }), "GDS"),
        (model(vec![]), "no geometry"),
        (json!("text"), "Invalid"),
    ] {
        assert!(draw(&payload, json!({})).err().unwrap().contains(reason));
    }
}

#[test]
fn broken_triangle_indices_are_an_error() {
    let mut broken = block("#ffffff");
    broken["shape"]["triangles"][0] = json!(999);
    assert!(draw(&model(vec![broken]), json!({})).is_err());
}
