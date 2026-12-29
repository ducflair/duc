import { afterAll, beforeAll, describe, expect, it, setDefaultTimeout } from "bun:test";
import { unzlibSync } from "fflate";
import fs from "fs";
import path from "path";
import {
  encodePng,
  fillBehind,
  getModelThumbnailBoundsUpdate,
  isGrayscaleColor,
  renderModelElementThumbnailWithResult,
  renderModelViewThumbnail,
  resolveThumbnailBackground,
} from "../src/thumbnails";
import { parseDuc } from "../src/parse";
import type { ModelViewConfig } from "../src/thumbnails/types";
import type { DucModelElement } from "../src/types/elements";
import { getDucFixturePath } from "./fixtures";

const OUTPUT_DIR = path.resolve(import.meta.dir, "output");
const PYTHON_MODEL_FILE_OUTPUT_DIR = path.resolve(import.meta.dir, "../../ducpy/.cache/test-generated-model-files");
const previousModelFileOutputDir = process.env.DUCPY_MODEL_FILE_OUTPUT_DIR;
// Cold STEP tessellation can exceed two minutes on hosted CPU runners.
setDefaultTimeout(300_000);

/** Reads back a PNG written by `encodePng`, whose rows all use the "up" filter. */
const decodePng = (png: Uint8Array) => {
  const view = new DataView(png.buffer, png.byteOffset, png.byteLength);
  const [width, height] = [view.getUint32(16), view.getUint32(20)];
  const rows = unzlibSync(png.subarray(41, 41 + view.getUint32(33)));
  const stride = width * 4;
  const pixels = new Uint8Array(stride * height);
  for (let y = 0; y < height; y++) {
    expect(rows[y * (stride + 1)]).toBe(2);
    for (let x = 0; x < stride; x++) {
      pixels[y * stride + x] = rows[y * (stride + 1) + 1 + x] + (y ? pixels[(y - 1) * stride + x] : 0);
    }
  }
  return { pixels, width, height };
};

const STANDARD = { cameraPreset: "iso", width: 1000, height: 750 } as const;
const UHD_4K = { cameraPreset: "iso", width: 3840, height: 2160, background: "#0f172a" } as const;
const metal = { metalness: 0.8, roughness: 0.2 };

/** Models from real drawings, with the views each is drawn from. */
const MODELS: { file: string; id: string; name: string; views: Record<string, ModelViewConfig> }[] = [
  { file: "universal.duc", id: "iF5wjSVLZKD5zGNdNZzjS", name: "boeing-step", views: {
    cutaway: { ...STANDARD, background: "#0f172a", clipping: { x: { enabled: true, value: 0, normal: null } }, material: { metalness: 0.85, roughness: 0.15 } },
    gold: { ...STANDARD, material: { metalness: 0.95, roughness: 0.1, ambientIntensity: 0.7, directIntensity: 1.5 } },
    steel: { ...STANDARD, material: { metalness: 0.8, roughness: 0.45, ambientIntensity: 0.5, directIntensity: 1.2 } },
    ceramic: { ...STANDARD, material: { metalness: 0.1, roughness: 0.05, ambientIntensity: 0.6, directIntensity: 1.4 } },
    carbon: { ...STANDARD, background: "#0f172a", material: { metalness: 0.2, roughness: 0.9, ambientIntensity: 0.4, directIntensity: 1 } },
    studio: { ...STANDARD, studio: { active: true } },
  } },
  { file: "universal.duc", id: "QA6bGH0_Iqp_mEeE_977H", name: "duplex-ifc", views: { iso: STANDARD } },
  { file: "universal.duc", id: "vipD8GMUxJiv1V2pJXzdU", name: "python-model", views: { iso: STANDARD, front: { ...STANDARD, cameraPreset: "front" } } },
  { file: "microscope-core.duc", id: "VEuusNQcj2c06qbIFRUPP", name: "microscope-core", views: {
    section: { ...STANDARD, background: "#f1f5f9", clipping: { x: { enabled: true, value: 0, normal: null }, intersection: false } },
    "4k": UHD_4K,
  } },
  { file: "microscope-core.duc", id: "Ijj0HtMrFqhwJvQkn2-7v", name: "microscope-tube-65", views: { iso: { ...STANDARD, material: metal } } },
  { file: "microscope-core.duc", id: "kTpjCYJju8vpNTFJafJ4C", name: "microscope-sample-platform", views: { iso: { ...STANDARD, material: metal } } },
  { file: "microscope-core.duc", id: "1MNKfDpNS3LmqqZaZay8l", name: "microscope-base-plate", views: { iso: { ...STANDARD, material: metal } } },
  { file: "microscope-core.duc", id: "uG_WYJyDAOt3hJR9aXAOv", name: "microscope-tube-lens-mount", views: { iso: { ...STANDARD, material: metal } } },
  { file: "microscope-core.duc", id: "ft-t2JOKeFQXeu5F_RGL6", name: "microscope-mechanical-coupler", views: { iso: { ...STANDARD, material: metal } } },
  { file: "microscope-core.duc", id: "NCGRKhXi9jGIWjaKSN_Z6", name: "microscope-assembly", views: { "4k": UHD_4K } },
  { file: "ponte-d-antonia-ferreira.duc", id: "11l1rHBjHiBnkU1e-FwKU", name: "bridge", views: { "4k": { ...UHD_4K, material: { metalness: 0.7, roughness: 0.3 } } } },
  { file: "empire-state-building.duc", id: "pDNeu_O5fUkI0o2qm9sAv", name: "empire-state-building", views: { "4k": UHD_4K } },
  { file: "satellite.duc", id: "Do3XCgudh_ZaWlUUWWRQ-", name: "satellite", views: { "4k": UHD_4K } },
  { file: "satellite.duc", id: "K7xW9d288_6a5uJomS2xu", name: "satellite-solar-panel", views: { iso: { ...STANDARD, material: { metalness: 0.85, roughness: 0.15, ambientIntensity: 0.6, directIntensity: 1.4 } } } },
  { file: "satellite.duc", id: "TUAZK03u8Z6X86j8xhVIH", name: "satellite-radiator", views: { iso: { ...STANDARD, background: "#0f172a", material: { metalness: 0.95, roughness: 0.25, ambientIntensity: 0.5, directIntensity: 1.3 } } } },
  { file: "satellite.duc", id: "p6IaBHbWzBVkkOuRM9fRo", name: "satellite-camera-board", views: { top: { ...STANDARD, cameraPreset: "top", material: { metalness: 0.3, roughness: 0.4, ambientIntensity: 0.7 } } } },
  { file: "colosseum.duc", id: "col2_3d_all", name: "colosseum", views: {
    "4k": { ...UHD_4K, material: { metalness: 0.1, roughness: 0.85 } },
    section: { ...STANDARD, cameraPreset: "front", background: "#ffffff", clipping: { x: { enabled: true, value: 10, normal: null } }, material: { metalness: 0.2, roughness: 0.7 } },
  } },
];

describe("models from real drawings", () => {
  beforeAll(() => {
    process.env.DUCPY_MODEL_FILE_OUTPUT_DIR = PYTHON_MODEL_FILE_OUTPUT_DIR;
    fs.mkdirSync(OUTPUT_DIR, { recursive: true });
  });

  afterAll(() => {
    if (previousModelFileOutputDir === undefined) delete process.env.DUCPY_MODEL_FILE_OUTPUT_DIR;
    else process.env.DUCPY_MODEL_FILE_OUTPUT_DIR = previousModelFileOutputDir;
  });

  for (const { file, id, name, views } of MODELS) {
    it(`draws ${name}`, async () => {
      const ducPath = await getDucFixturePath(file);
      const { elements, files, filesData } = await parseDuc(new Blob([await Bun.file(ducPath).arrayBuffer()]));
      const element = elements.find((candidate) => candidate.type === "model" && candidate.id === id) as DucModelElement;
      expect(element).toBeDefined();
      const pictures = new Set<string>();
      for (const [view, viewConfig] of Object.entries(views)) {
        const result = await renderModelElementThumbnailWithResult(element, { ducPath, files, filesData, viewConfig, timeoutMs: 240_000 });
        fs.writeFileSync(path.join(OUTPUT_DIR, `${name}-${view}.png`), result.data);
        const image = decodePng(result.data);
        expect([image.width, image.height]).toEqual([result.width, result.height]);
        expect(Math.max(image.width, image.height)).toBe(Math.max(1200, viewConfig.width!));
        const colors = new Set(new Uint32Array(image.pixels.buffer));
        expect(colors.size).toBeGreaterThan(4);
        const [corner] = new Uint32Array(image.pixels.buffer);
        const drawn = new Uint32Array(image.pixels.buffer).reduce((count, color) => count + Number(color !== corner), 0);
        expect(drawn / (image.width * image.height)).toBeGreaterThan(0.02);
        if (viewConfig.background) expect(image.pixels.every((value, i) => i % 4 !== 3 || value === 255)).toBe(true);
        else expect(colors.has(0)).toBe(true);
        pictures.add(result.base64);
      }
      expect(pictures.size).toBe(Object.keys(views).length);
    });
  }
});

const square = (extra: object = {}) => ({ id: "/m", name: "m", parts: [{
  id: "/m/s", name: "s", type: "shapes", state: [1, 1], color: "#ff0000", loc: null,
  shape: { vertices: [0, 0, 0, 10, 0, 0, 10, 0, 10, 0, 0, 10], normals: Array(4).fill([0, -1, 0]).flat(), triangles: [0, 1, 2, 0, 2, 3], edges: [] }, ...extra }] });

describe("thumbnail output", () => {
  it("resolves background colors respecting user preference and defaulting to transparent", () => {
    expect(resolveThumbnailBackground(undefined)).toBe("transparent");
    expect(resolveThumbnailBackground("")).toBe("transparent");
    expect(resolveThumbnailBackground("transparent")).toBe("transparent");
    expect(resolveThumbnailBackground("#3498db")).toBe("#3498db");
    expect(isGrayscaleColor("#888888")).toBe(true);
    expect(isGrayscaleColor("#3498db")).toBe(false);
  });

  it("writes PNG files that read back unchanged", () => {
    const image = { pixels: Uint8Array.from({ length: 5 * 3 * 4 }, (_, i) => (i * 37) % 256), width: 5, height: 3 };
    expect(decodePng(encodePng(image))).toEqual(image);
  });

  it("puts a color behind see-through pixels", () => {
    const image = { pixels: Uint8Array.of(255, 0, 0, 128, 0, 0, 0, 0, 1, 2, 3, 255), width: 3, height: 1 };
    fillBehind(image, "#0000ff");
    expect([...image.pixels]).toEqual([128, 0, 127, 255, 0, 0, 255, 255, 1, 2, 3, 255]);
    expect(() => fillBehind(image, "no color")).toThrow("Unsupported background color");
  });

  it("hands other formats to the host's encoder with the background applied", async () => {
    const corner = async (background?: string) => {
      let first: number[] = [];
      const encodeImage = ({ pixels }: { pixels: Uint8Array }) => { first = [...pixels.subarray(0, 4)]; return Uint8Array.of(1); };
      const viewConfig = { cameraPreset: "front" as const, background, trimTransparentBounds: false };
      const result = await renderModelViewThumbnail({ shapes: square(), viewConfig, format: "jpeg" }, { encodeImage });
      expect(result).toMatchObject({ format: "jpeg", data: Uint8Array.of(1), backend: "cpu" });
      return first;
    };
    expect(await corner()).toEqual([255, 255, 255, 255]);
    expect(await corner("#102030")).toEqual([16, 32, 48, 255]);
  });

  it("leaves 2D drawings to ducpdf", async () => {
    const element = { id: "m", type: "model", modelType: "DXF", width: 100, height: 100, fileIds: [] } as unknown as DucModelElement;
    await expect(renderModelElementThumbnailWithResult(element)).rejects.toThrow("Use ducpdf for DXF outputs");
    await expect(renderModelViewThumbnail({ modelType: "svg", shapes: square() })).rejects.toThrow("Use ducpdf for SVG outputs");
  });

  it("computes proportional bounds updates", () => {
    const element = { width: 200, height: 200 } as DucModelElement;
    expect(getModelThumbnailBoundsUpdate(element, 400, 200)).toEqual({ width: 200, height: 100 });
    expect(getModelThumbnailBoundsUpdate(element, 300, 300)).toBeNull();
  });
});
