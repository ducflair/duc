/**
 * Draws a model with three-cad-viewer and with this crate, and reports how much they differ:
 *
 *   bun scripts/viewer/compare.ts geometry.json [view.json] [output folder]
 *
 * `view.json` is a `ModelViewConfig` from ducjs. Run it after changing the renderer or upgrading
 * three-cad-viewer. Build ducjs first.
 */
import path from "node:path";
import { resolveModelViewConfig } from "../../../ducjs/src/thumbnails/cameraPresets";
import { renderModelViewThumbnail } from "../../../ducjs/src/thumbnails/render";
import { runInChrome } from "../chrome";

const [geometry, view, output = "comparison"] = process.argv.slice(2);
if (!geometry) throw new Error("Usage: compare.ts geometry.json [view.json] [output folder]");
const shapes = await Bun.file(geometry).json();
// Uncropped and at a size neither enlarges, so that the pixels of both pictures line up.
const viewConfig = { ...(view ? await Bun.file(view).json() : {}), width: 1200, height: 900, background: undefined, trimTransparentBounds: false };

const viewer = await runInChrome(path.join(import.meta.dir, "page.ts"), { shapes, config: resolveModelViewConfig(viewConfig) });
const drawn = await renderModelViewThumbnail({ shapes, viewConfig });
await Bun.write(path.join(output, "viewer.png"), viewer);
await Bun.write(path.join(output, "model-raster.png"), drawn.data);

const difference = await runInChrome(path.join(import.meta.dir, "difference.ts"), [viewer, drawn.data].map((png) => Buffer.from(png).toString("base64")));
const { mean, wrong } = JSON.parse(new TextDecoder().decode(difference));
console.log(`mean difference ${mean.toFixed(2)} of 255, ${(wrong * 100).toFixed(2)}% of pixels clearly wrong, pictures in ${output}`);
