import { describe, expect, it } from "bun:test";
import { resolveModelViewConfig } from "../src/thumbnails/cameraPresets";
import type { Viewer3DState } from "../src/types/elements";

const savedView = (up: string) => ({
  camera: { position: [10, 10, 10], target: [0, 0, 0], quaternion: [0, 0, 0, 1], zoom: 1, ortho: true, up },
}) as unknown as Viewer3DState;

describe("resolveModelViewConfig", () => {
  it("stands the model on Z when a preset looks straight down", () => {
    const config = resolveModelViewConfig({ cameraPreset: "top" });
    expect(config.camera.up).toEqual([0, 1, 0]);
    expect(config.upAxis).toBe("Z");
  });

  it("keeps the saved axis unless a preset replaces the camera", () => {
    expect(resolveModelViewConfig(undefined, savedView("Y")).upAxis).toBe("Y");
    expect(resolveModelViewConfig(undefined, savedView("Z")).upAxis).toBe("Z");
    expect(resolveModelViewConfig({ cameraPreset: "front" }, savedView("Y")).upAxis).toBe("Z");
  });
});
