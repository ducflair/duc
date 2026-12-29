# model-raster (Rust)

<p align="center">
  <br/>
  <a href="https://duc.ducflair.com" target="_blank"><img width="256px" src="https://cdn.jsdelivr.net/gh/ducflair/assets@main/src/duc/duc-extended.png" /></a>
  <p align="center">Draws CAD models to pixels on the CPU</p>
  <p align="center" style="align: center;">
    <a href="https://crates.io/crates/model-raster/"><img src="https://shields.io/badge/Crates-FFC933?logo=Rust&logoColor=646464&style=round-square" alt="Crates" /></a>
    <a href="https://github.com/ducflair/duc/releases"><img src="https://img.shields.io/crates/v/model-raster?style=round-square&label=latest%20stable" alt="Crates.io model-raster@latest release" /></a>
    <a href="https://crates.io/crates/model-raster"><img src="https://img.shields.io/crates/d/model-raster?style=round-square&color=salmon" alt="Downloads" /></a>
    <img src="https://shields.io/badge/Rust-CE412B?logo=Rust&logoColor=fff&style=round-square" alt="Rust" />
  </p>
</p>

`model-raster` draws the geometry JSON of [three-cad-viewer](https://github.com/bernhard-42/three-cad-viewer)
(as written by `ocp-tessellate` and `ducpy`) the way that viewer shows it, without a browser or a GPU.
It runs natively and as WebAssembly, and gives the same picture on both.

## Features

- Parts, edges, transparency, section cuts, explode, zebra stripes, textures and image faces
- Studio mode: render materials, glass, HDR environments, soft shadows and ambient occlusion
- Orthographic and perspective cameras, with pictures cropped to the model
- Animated models are drawn at rest

Chip layouts (`"type": "polygon"`) are not supported.

## Installation

```bash
cargo add model-raster
```

## Usage

The view is the configuration `ducjs` resolves with `resolveModelViewConfig`, as JSON:

```rust
use model_raster::{render, View};

let geometry = br##"{ "id": "/m", "name": "m", "parts": [{
  "id": "/m/face", "name": "face", "type": "shapes", "state": [1, 1], "color": "#3366cc", "loc": null,
  "shape": { "vertices": [0,0,0, 20,0,0, 20,0,10, 0,0,10], "normals": [0,-1,0, 0,-1,0, 0,-1,0, 0,-1,0],
             "triangles": [0,1,2, 0,2,3], "edges": [] } }] }"##;

let view: View = serde_json::from_str(r##"{
  "width": 1200, "height": 900, "trim": true, "trimPadding": 2, "longEdge": 1200, "explicitCamera": false,
  "camera": { "position": [-100, -100, 100], "target": [0, 0, 0], "ortho": true, "zoom": 1, "up": "Z" },
  "display": { "wireframe": false, "transparent": false, "blackEdges": false },
  "material": { "ambientIntensity": 1, "directIntensity": 1.1, "metalness": 0.3, "roughness": 0.65,
                "edgeColor": 7368816, "defaultOpacity": 0.5 },
  "clipping": { "x": { "enabled": false, "value": 0 }, "y": { "enabled": false, "value": 0 },
                "z": { "enabled": false, "value": 0 }, "intersection": false },
  "explode": { "active": false, "value": 0 },
  "zebra": { "active": false, "stripeCount": 9, "stripeDirection": 0, "colorScheme": "blackwhite",
             "opacity": 1, "mappingMode": "reflection" },
  "studio": { "active": false, "environment": "studio", "envIntensity": 1, "envRotation": 0,
              "toneMapping": "neutral", "exposure": 1, "shadowIntensity": 0.5, "shadowSoftness": 0.3,
              "aoIntensity": 0.5, "metalness": 0, "roughness": 0.4 }
}"##)?;

let image = render(geometry, &view, None)?;
// Straight-alpha RGBA, one byte per channel.
assert_eq!(image.pixels.len(), image.width * image.height * 4);
# Ok::<(), Box<dyn std::error::Error>>(())
```

The last argument is a Radiance HDR file for Studio environments other than the built-in room.

In JavaScript, use `ducjs/thumbnails`, which ships this crate as WebAssembly.

Build with optimizations: unoptimized builds are many times slower. For WebAssembly, enable
`+simd128` as `.cargo/config.toml` does here.

## Development

```bash
cargo test
# Compare with the real viewer in an installed Chrome
bun scripts/viewer/compare.ts geometry.json view.json
# Recreate the built-in room's light after a three-cad-viewer upgrade
bun scripts/studio-light/bake.ts
```

## License

MIT, see [LICENSE](LICENSE). The renderer follows three.js and three-cad-viewer, both MIT; their
notices are in [THIRD_PARTY_LICENSES](THIRD_PARTY_LICENSES).
