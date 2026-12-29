import { expect, test } from "bun:test";
import { drawModelGeometry, loadModelRaster } from "../src/thumbnails/modelRaster";

const module = await loadModelRaster();
const triangle = (extra: object = {}) => new TextEncoder().encode(JSON.stringify({ id: "/m", name: "m", parts: [{
  id: "/m/t", name: "t", type: "shapes", state: [1, 1], color: "#ff0000", loc: null,
  shape: { vertices: [0, 0, 0, 10, 0, 0, 0, 0, 10], normals: [0, -1, 0, 0, -1, 0, 0, -1, 0], triangles: [0, 1, 2], edges: [] }, ...extra }] }));

test("draws a trimmed picture at the size thumbnails use", async () => {
  const image = await drawModelGeometry(module, triangle(), { cameraPreset: "front", width: 800, height: 600 });
  expect([image.width, image.height, image.background]).toEqual([1200, 1200, "transparent"]);
  expect(image.pixels.byteLength).toBe(1200 * 1200 * 4);
  // The right angle is bottom left, so the top right corner stays empty.
  expect(image.pixels[(1190 * 1200 + 10) * 4 + 3]).toBe(255);
  expect(image.pixels[(10 * 1200 + 1190) * 4 + 3]).toBe(0);
});

test("keeps the requested shape when not trimmed", async () => {
  const image = await drawModelGeometry(module, triangle(), { cameraPreset: "front", width: 600, height: 1500, trimTransparentBounds: false });
  expect([image.width, image.height]).toEqual([600, 1500]);
});

test("draws Studio mode with its shadow", async () => {
  const draw = (shadowIntensity: number) => drawModelGeometry(module, triangle({ renderback: true }), { cameraPreset: "iso", studio: { active: true, shadowIntensity } });
  const [lit, shaded] = await Promise.all([draw(0), draw(1)]);
  const isShadow = (pixels: Uint8Array) => pixels.some((_, i) => i % 4 === 3 && pixels[i] > 40 && pixels[i] < 200 && pixels[i - 1] + pixels[i - 2] + pixels[i - 3] === 0);
  expect([isShadow(lit.pixels), isShadow(shaded.pixels)]).toEqual([false, true]);
});

test("reports why a model cannot be drawn", async () => {
  await expect(drawModelGeometry(module, triangle({ type: "polygon" }))).rejects.toThrow("Polygon layouts are not supported");
});
