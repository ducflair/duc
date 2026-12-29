mod common;

use common::{area, block, draw, model, picture, pixel};
use model_raster::{render, Image};
use serde_json::{json, Value};

/// Seen from the front and above, with only the effects a test asks for.
fn studio(settings: Value, view: Value) -> Value {
    let mut changes = json!({
        "camera": { "position": [0, -100, 80] },
        "studio": { "active": true, "shadowIntensity": 0, "aoIntensity": 0 }
    });
    settings.as_object().unwrap().iter().for_each(|(key, value)| changes["studio"][key] = value.clone());
    view.as_object().unwrap().iter().for_each(|(key, value)| changes[key] = value.clone());
    changes
}

fn part(changes: Value) -> Value {
    let mut part = block("#804020");
    changes.as_object().unwrap().iter().for_each(|(key, value)| part[key] = value.clone());
    part
}

/// Pixels holding shadow rather than a part.
fn shadow_columns(image: &Image) -> Vec<usize> {
    (0..image.width)
        .flat_map(|x| (0..image.height).map(move |y| (x, y)))
        .filter(|(x, y)| matches!(pixel(image, *x, *y), [0, 0, 0, 8..=254]))
        .map(|(x, _)| x)
        .collect()
}

#[test]
fn studio_lights_parts_and_leaves_the_room_out() {
    let image = draw(&model(vec![block("#804020")]), studio(json!({}), json!({}))).unwrap();
    assert_eq!(pixel(&image, 0, 0), [0; 4]);
    let [red, green, blue, alpha] = pixel(&image, 200, 150);
    assert!(alpha == 255 && red > green && green > blue);
    let brighter = draw(&model(vec![block("#804020")]), studio(json!({ "envIntensity": 2 }), json!({}))).unwrap();
    assert!(pixel(&brighter, 200, 150)[0] > red);
}

#[test]
fn finish_changes_solid_parts_and_leaves_clear_ones_polished() {
    let color = |part: Value, settings: Value| pixel(&draw(&model(vec![part]), studio(settings, json!({}))).unwrap(), 200, 150);
    let metal = json!({ "metalness": 1, "roughness": 0.1 });
    let (plastic, metallic) = (color(block("#804020"), json!({})), color(block("#804020"), metal.clone()));
    assert_ne!(plastic, metallic);
    assert!(metallic[0] > metallic[2], "metal tints what it reflects: {metallic:?}");
    assert_ne!(metallic, color(block("#804020"), json!({ "metalness": 1, "roughness": 1 })));
    let pane = || part(json!({ "alpha": 0.2 }));
    assert_eq!(color(pane(), json!({})), color(pane(), metal));
}

#[test]
fn studio_ignores_sections_edges_and_stripes() {
    let plain = draw(&model(vec![block("#804020")]), studio(json!({}), json!({}))).unwrap();
    let busy = json!({
        "clipping": { "x": { "enabled": true, "value": 0, "normal": [-1, 0, 0] } },
        "zebra": { "active": true },
        "display": { "wireframe": true, "transparent": true }
    });
    let mut bare = block("#804020");
    bare["state"] = json!([1, 0]);
    assert!(draw(&model(vec![block("#804020")]), studio(json!({}), busy)).unwrap().pixels == plain.pixels);
    assert!(draw(&model(vec![bare]), studio(json!({}), json!({}))).unwrap().pixels == plain.pixels);
}

#[test]
fn shadows_fall_on_the_background_and_turn_with_the_room() {
    let shaded = |rotation: f64| {
        let settings = json!({ "shadowIntensity": 1, "shadowSoftness": 0, "envRotation": rotation });
        draw(&model(vec![block("#804020")]), studio(settings, json!({}))).unwrap()
    };
    let average = |columns: Vec<usize>| {
        assert!(columns.len() > 100, "{} pixels in shadow", columns.len());
        columns.iter().sum::<usize>() / columns.len()
    };
    let (one_way, other_way) = (average(shadow_columns(&shaded(0.))), average(shadow_columns(&shaded(120.))));
    assert!(one_way.abs_diff(other_way) > 40, "{one_way} {other_way}");
    let unlit = draw(&model(vec![block("#804020")]), studio(json!({}), json!({}))).unwrap();
    assert!(shadow_columns(&unlit).is_empty());
}

#[test]
fn trimming_keeps_the_whole_shadow() {
    let settings = json!({ "shadowIntensity": 1, "envRotation": 90 });
    let image = draw(&model(vec![block("#804020")]), studio(settings, json!({ "trim": true }))).unwrap();
    assert_eq!(image.width.max(image.height), 400);
    let [left, top, right, bottom] = area(&image);
    assert!(left <= 4 && top <= 4 && right + 4 >= image.width && bottom + 4 >= image.height);
    let faint = |x, y| pixel(&image, x, y)[..3] != [0; 3] || pixel(&image, x, y)[3] < 40;
    assert!((0..image.width).all(|x| faint(x, 0) && faint(x, image.height - 1)));
}

#[test]
fn corners_darken_where_parts_meet() {
    let near = part(json!({ "loc": [[0, -6, -8], [0, 0, 0, 1]] }));
    let payload = model(vec![block("#808080"), near]);
    let brightness = |ao: f64| {
        let image = draw(&payload, studio(json!({ "aoIntensity": ao }), json!({}))).unwrap();
        image.pixels.chunks_exact(4).map(|pixel| u64::from(pixel[1])).sum::<u64>()
    };
    assert!(brightness(3.) < brightness(0.));
}

#[test]
fn clear_parts_show_what_is_behind_them() {
    let pane = part(json!({ "color": "#ffffff", "alpha": 0.2, "loc": [[0, -20, 0], [0, 0, 0, 1]] }));
    let front = json!({ "camera": { "position": [0, -100, 0] } });
    let color = |behind: &str| {
        let image = draw(&model(vec![pane.clone(), block(behind)]), studio(json!({}), front.clone())).unwrap();
        pixel(&image, 200, 150)
    };
    let (red, blue) = (color("#ff0000"), color("#0000ff"));
    assert!(red[0] > red[2] && blue[2] > blue[0]);
    let alone = draw(&model(vec![pane.clone()]), studio(json!({}), front.clone())).unwrap();
    assert!((1..255).contains(&pixel(&alone, 200, 150)[3]));
}

fn middle(payload: &Value, settings: Value) -> [u8; 4] {
    pixel(&draw(payload, studio(settings, json!({ "camera": { "position": [0, -100, 0] } }))).unwrap(), 200, 150)
}

fn tagged(name: &str, materials: Value) -> Value {
    let mut payload = model(vec![part(json!({ "color": "#3366cc", "material": name }))]);
    payload["materials"] = materials;
    payload
}

#[test]
fn named_materials_keep_their_look_whatever_the_finish() {
    let polished = json!({ "metalness": 1, "roughness": 0.1 });
    let own = |name: &str| middle(&tagged(name, json!(null)), json!({}));
    let gold = own("gold");
    assert!(gold[0] > gold[2].saturating_add(50), "{gold:?}");
    for name in ["gold", "rubber-red", "glass-tinted", "unknown"] {
        assert_eq!(own(name), middle(&tagged(name, json!(null)), polished.clone()), "{name}");
    }
    // A material that does not exist leaves the part plastic in its own color.
    assert_eq!(own("unknown"), middle(&model(vec![part(json!({ "color": "#3366cc" }))]), json!({})));
    // Materials only show in Studio mode.
    let cad = |payload: &Value| draw(payload, json!({})).unwrap().pixels;
    assert!(cad(&tagged("gold", json!(null))) == cad(&model(vec![part(json!({ "color": "#3366cc" }))])));
}

#[test]
fn the_models_own_materials_come_first() {
    let plastic = middle(&tagged("a", json!({ "a": "builtin:plastic-glossy" })), json!({}));
    assert!(plastic[2] > plastic[0], "presets from the table take the part's color: {plastic:?}");
    let red = middle(&tagged("a", json!({ "a": { "builtin": "plastic-glossy", "color": "#ff0000" } })), json!({}));
    let green = middle(&tagged("gold", json!({ "gold": { "values": { "color": [0, 1, 0], "roughness": 0.5 }, "textures": {} } })), json!({}));
    assert!(red[0] > red[2] && green[1] > green[0], "{red:?} {green:?}");
    let glow = middle(&tagged("a", json!({ "a": { "values": { "color": [0, 0, 0], "emissive": [0, 0, 1] }, "textures": {} } })), json!({}));
    assert!(glow[2] > glow[0].saturating_add(80), "{glow:?}");
}

#[test]
fn pictures_color_parts_and_cut_holes_into_them() {
    let halves = |left: [u8; 3], right: [u8; 3]| picture(16, 16, move |x, _| if x < 8 { left } else { right });
    let material = |textures: Value| tagged("a", json!({ "a": { "values": { "color": [1, 1, 1] }, "textures": textures } }));
    let sides = |payload: &Value| {
        let image = draw(payload, studio(json!({}), json!({ "camera": { "position": [0, -100, 0] } }))).unwrap();
        // Without texture coordinates a picture spans the longest side.
        [pixel(&image, 100, 150), pixel(&image, 300, 150)]
    };
    let [left, right] = sides(&material(json!({ "color": halves([255, 0, 0], [0, 0, 255]) })));
    assert!(left[0] > left[2] && right[2] > right[0], "{left:?} {right:?}");
    let [left, right] = sides(&material(json!({ "opacity": halves([0; 3], [255; 3]) })));
    assert!(left[3] == 0 && right[3] == 255, "{left:?} {right:?}");
    let [left, right] = sides(&material(json!({ "color": "https://example.com/wood.png" })));
    assert_eq!(left, right, "pictures that are not in the file are left out");
}

#[test]
fn blended_materials_mix_with_what_is_behind() {
    let film = |opacity: f64| {
        let mut payload = tagged("film", json!({ "film": { "values": { "color": [1, 1, 1], "opacity": opacity }, "textures": {} } }));
        payload["parts"][0]["loc"][0] = json!([0, -20, 0]);
        let alone = middle(&payload, json!({}));
        payload["parts"].as_array_mut().unwrap().push(block("#ff0000"));
        (alone[3], middle(&payload, json!({})))
    };
    let ((thin_alpha, thin), (thick_alpha, thick)) = (film(0.2), film(0.8));
    assert!((50..=52).contains(&thin_alpha) && (203..=205).contains(&thick_alpha), "{thin_alpha} {thick_alpha}");
    assert!(thin[3] == 255 && thick[3] == 255 && thin[1] < thick[1], "{thin:?} {thick:?}");
}

/// A panorama with a lamp on one side of a dim sky.
fn panorama(lamp_column: usize) -> Vec<u8> {
    let mut file = b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 64 +X 128\n".to_vec();
    for y in 0..64 {
        for x in 0..128 {
            let is_lamp = (12..20).contains(&y) && (lamp_column..lamp_column + 8).contains(&x);
            file.extend(if is_lamp { [255, 200, 150, 134] } else { [60, 90, 200, 128] });
        }
    }
    file
}

/// The same file with every row run-length encoded, as most HDR files are.
fn compressed(file: &[u8]) -> Vec<u8> {
    let header = file.len() - 64 * 128 * 4;
    let mut packed = file[..header].to_vec();
    for row in file[header..].chunks(128 * 4) {
        packed.extend([2, 2, 0, 128]);
        for channel in 0..4 {
            let values: Vec<u8> = row.iter().skip(channel).step_by(4).copied().collect();
            for run in values.chunk_by(|a, b| a == b) {
                // Runs of up to 127 equal values, or values as they are.
                for piece in run.chunks(127) {
                    if piece.len() > 2 { packed.extend([128 + piece.len() as u8, piece[0]]) } else { packed.push(piece.len() as u8); packed.extend(piece) }
                }
            }
        }
    }
    packed
}

#[test]
fn panoramas_light_the_model_and_cast_its_shadow() {
    let payload = model(vec![block("#ffffff")]).to_string();
    let lit = |environment: &str, file: Option<&[u8]>| {
        let settings = json!({ "environment": environment, "shadowIntensity": 1, "shadowSoftness": 0 });
        render(payload.as_bytes(), &common::view(studio(settings, json!({}))), file).unwrap()
    };
    let average = |image: &Image| {
        let columns = shadow_columns(image);
        assert!(columns.len() > 100, "{} pixels in shadow", columns.len());
        columns.iter().sum::<usize>() / columns.len()
    };
    let (one_way, other_way) = (lit("a.hdr", Some(&panorama(0))), lit("a.hdr", Some(&panorama(64))));
    assert!(average(&one_way).abs_diff(average(&other_way)) > 40);
    let front = pixel(&one_way, 200, 200);
    assert!(front[2] > front[0], "the blue sky tints the front: {front:?}");
    assert!(lit("a.hdr", Some(&compressed(&panorama(0)))).pixels == one_way.pixels);
    let room = lit("studio", None);
    assert!(lit("a.hdr", None).pixels == room.pixels && lit("a.hdr", Some(b"not a panorama")).pixels == room.pixels);
    let unlit = draw(&model(vec![block("#ffffff")]), studio(json!({ "environment": "none" }), json!({}))).unwrap();
    assert!(lit("none", None).pixels == unlit.pixels && pixel(&unlit, 200, 150) == [0, 0, 0, 255]);
}
