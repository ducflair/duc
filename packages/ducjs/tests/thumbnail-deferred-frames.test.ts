import { expect, test } from "bun:test";
import { deferFrames } from "../src/thumbnails/lib/deferredFrames";

test("scene preparation draws nothing but keeps matrices current, then frames resume", () => {
  const drawn: string[] = [];
  const updated: string[] = [];
  const renderer = { render: () => { drawn.push("frame"); } };
  const original = renderer.render;
  const scene = { updateMatrixWorld: () => updated.push("scene") };
  const camera = { parent: null, updateMatrixWorld: () => updated.push("camera") };

  const resume = deferFrames(renderer);
  (renderer.render as any)(scene, camera);
  (renderer.render as any)(scene, { ...camera, parent: scene });
  expect(drawn).toEqual([]);
  expect(updated).toEqual(["scene", "camera", "scene"]);

  resume();
  expect(renderer.render).toBe(original);
  (renderer.render as any)(scene, camera);
  expect(drawn).toEqual(["frame"]);
});
