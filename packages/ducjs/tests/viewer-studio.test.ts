import { expect, test } from "bun:test";
import { Box3, Vector3 } from "three";
import { resolveModelViewConfig } from "../src/thumbnails/cameraPresets";
import { includeStudioShadow } from "../src/thumbnails/lib/studio-capture";
import { DEFAULT_VIEWER_STUDIO, resolveViewerStudio } from "../src/utils/viewerStudio";
import {
  applyViewerStudioSettings,
  enterViewerStudio,
  isViewerStudioOn,
  leaveViewerStudio,
  readViewerStudio,
} from "../src/utils/viewerStudioMode";

const createViewer = (environmentsReady = Promise.resolve()) => {
  const settings = new Map<string, unknown>([
    ["up", "Z"], ["studioEnvironment", "studio"], ["studioEnvRotation", 0], ["studioShadowIntensity", 0.5],
  ]);
  const log: string[] = [];
  const downloads = new Map<string, () => void>();
  const nestedGroup = {
    _studioMaterialCache: new Map<string, { metalness: number; roughness: number; transmission: number }>(),
    enterStudioMode: async () => {
      const plastic = () => ({ metalness: 0, roughness: 0.4, transmission: 0 });
      nestedGroup._studioMaterialCache = new Map([
        [":#ff0000:1", plastic()],
        [":#ff0000:1:back", plastic()],
        [":#ffffff:0.5", { metalness: 0, roughness: 0, transmission: 0.5 }],
        ["brass:#ff0000:1", { metalness: 1, roughness: 0.2, transmission: 0 }],
      ]);
    },
    leaveStudioMode: () => log.push("restore materials"),
  };
  const viewer = {
    isStudioActive: false,
    renderer: {},
    state: { get: (key: string) => settings.get(key) },
    rendered: { nestedGroup },
    update: () => log.push("redraw"),
    envManager: {
      use4kEnvMaps: false,
      setUse4kEnvMaps: async () => {},
      loadEnvironment: async (name: string) => {
        await environmentsReady;
        if (name.startsWith("slow")) await new Promise<void>((resolve) => downloads.set(name, resolve));
      },
      getLightDetection: () => ({ lights: [{ direction: [0.6, 0.8, 0] as [number, number, number] }] }),
    },
    setStudioEnvironment: (name: string) => {
      settings.set("studioEnvironment", name);
      log.push(`show ${name}`);
    },
    setStudioExposure: (value: number) => settings.set("studioExposure", value),
    render: () => log.push("render"),
    enterStudioMode: async () => {
      viewer.isStudioActive = true;
      await nestedGroup.enterStudioMode();
      log.push("enter");
    },
    leaveStudioMode: () => {
      viewer.isStudioActive = false;
      log.push("leave");
    },
  };
  return { viewer, log, downloads };
};

test("views saved before Studio mode existed resolve to its defaults, turned off", () => {
  expect(resolveModelViewConfig({}).studio).toEqual(DEFAULT_VIEWER_STUDIO);
  expect(resolveViewerStudio({ exposure: "bright", envIntensity: 2 })).toEqual({ ...DEFAULT_VIEWER_STUDIO, envIntensity: 2 });
  expect(resolveModelViewConfig({ studio: { active: true } }).studio.active).toBe(true);
});

test("leaving while the environment still loads never shows Studio", async () => {
  let finishLoading = () => {};
  const { viewer, log } = createViewer(new Promise((resolve) => { finishLoading = resolve; }));
  const entering = enterViewerStudio(viewer);
  expect(isViewerStudioOn(viewer)).toBe(true);
  leaveViewerStudio(viewer);
  finishLoading();
  await entering;
  expect(log).toEqual([]);
  expect(isViewerStudioOn(viewer)).toBe(false);
});

test("a new scene leaves Studio before it is drawn and enters it again afterwards", async () => {
  const { viewer, log } = createViewer();
  await enterViewerStudio(viewer);
  viewer.render();
  await enterViewerStudio(viewer);
  expect(log).toEqual(["enter", "leave", "render", "enter"]);
});

test("the newest environment wins when an earlier download finishes later", async () => {
  const { viewer, log, downloads } = createViewer();
  await enterViewerStudio(viewer);
  const first = applyViewerStudioSettings(viewer, { environment: "slow-a" });
  const second = applyViewerStudioSettings(viewer, { environment: "slow-b", exposure: 1.5 });
  expect(readViewerStudio(viewer)).toMatchObject({ active: true, environment: "slow-b", exposure: 1.5 });
  await Bun.sleep(0);
  downloads.get("slow-b")!();
  await second;
  downloads.get("slow-a")!();
  await Bun.sleep(0);
  downloads.get("slow-b")!();
  await first;
  expect(log).toEqual(["enter", "show slow-b"]);
});

test("the finish reaches solid parts without a render material, also after a rebuild", async () => {
  const { viewer, log } = createViewer();
  const { nestedGroup } = viewer.rendered;
  const finishes = () => [...nestedGroup._studioMaterialCache.values()].map(({ metalness, roughness }) => [metalness, roughness]);
  await applyViewerStudioSettings(viewer, { metalness: 1 });
  await enterViewerStudio(viewer);
  expect(finishes()).toEqual([[1, 0.4], [1, 0.4], [0, 0], [1, 0.2]]);
  await applyViewerStudioSettings(viewer, { metalness: 0.5, roughness: 0.1 });
  expect(finishes()).toEqual([[0.5, 0.1], [0.5, 0.1], [0, 0], [1, 0.2]]);
  await nestedGroup.enterStudioMode();
  expect(finishes()).toEqual([[0.5, 0.1], [0.5, 0.1], [0, 0], [1, 0.2]]);
  expect(readViewerStudio(viewer)).toMatchObject({ metalness: 0.5, roughness: 0.1 });
  expect(log).toEqual(["enter", "redraw"]);
});

test("the frame has room for the shadow on the floor", () => {
  const { viewer } = createViewer();
  const bounds = new Box3(new Vector3(0, 0, 0), new Vector3(10, 10, 20));
  includeStudioShadow(viewer as any, bounds);
  expect(bounds.min.x).toBeCloseTo(-15);
  expect(bounds.max.toArray()).toEqual([10, 10, 20]);
});
