import type { Viewer3DState } from "../types/elements";
import { resolveModelViewConfig } from "./cameraPresets";
import type { ModelViewConfig } from "./types";

export interface ModelImage {
  /** Straight-alpha RGBA on a transparent background. */
  pixels: Uint8Array;
  width: number;
  height: number;
  /** CSS color to put behind the model, or "transparent". */
  background: string;
}

interface RasterExports {
  memory: WebAssembly.Memory;
  allocate(length: number): number;
  draw(geometry: number, geometryLength: number, view: number, viewLength: number, panorama: number, panoramaLength: number): number;
}

/** The renderer's WebAssembly file, built from the `model-raster` crate. */
export const MODEL_RASTER_WASM = "model_raster.wasm";

let compiled: Promise<WebAssembly.Module> | null = null;

const compileBundledModule = async () => {
  const url = new URL("../../dist/model_raster.wasm", import.meta.url);
  if (typeof process !== "undefined" && process.versions?.node) {
    const { readFile } = await import("node:fs/promises");
    return WebAssembly.compile(new Uint8Array(await readFile(url)));
  }
  const response = await fetch(url);
  if (!response.ok) throw new Error(`Cannot load the model renderer: ${response.status} ${response.statusText}`);
  return WebAssembly.compile(await response.arrayBuffer());
};

/** Compiles the renderer that ships with this package. Later calls return the same module. */
export const loadModelRaster = (): Promise<WebAssembly.Module> => {
  compiled ??= compileBundledModule().catch((error) => {
    compiled = null;
    throw error;
  });
  return compiled;
};

const MIN_LONG_EDGE = 1200;

const resolveView = (viewConfig?: ModelViewConfig, viewerState?: Viewer3DState | null) => {
  const config = resolveModelViewConfig(viewConfig, viewerState);
  const longEdge = Math.round(Math.max(config.targetLongEdge, config.width, config.height, MIN_LONG_EDGE));
  const aspect = config.width / config.height;
  const { position, target, ortho, zoom } = config.camera;
  return {
    background: config.background,
    view: {
      width: Math.max(1, aspect < 1 ? Math.round(longEdge * aspect) : longEdge),
      height: Math.max(1, aspect < 1 ? longEdge : Math.round(longEdge / aspect)),
      longEdge,
      trim: config.trimTransparentBounds,
      trimPadding: config.trimPaddingPx,
      explicitCamera: Boolean(config.hasExplicitCamera),
      camera: { position, target, ortho: ortho !== false, zoom: zoom || 1, up: config.upAxis },
      display: config.display,
      material: config.material,
      clipping: config.clipping,
      explode: config.explode,
      zebra: config.zebra,
      studio: config.studio,
    },
  };
};

export interface DrawOptions {
  /** Radiance HDR file of the Studio environment. The built-in studio lights the model without it. */
  environment?: Uint8Array;
}

/** Draws a model's geometry JSON without a browser. Throws when there is nothing to draw. */
export const drawModelGeometry = async (
  module: WebAssembly.Module,
  geometry: Uint8Array,
  viewConfig?: ModelViewConfig,
  viewerState?: Viewer3DState | null,
  { environment = new Uint8Array() }: DrawOptions = {},
): Promise<ModelImage> => {
  const { view, background } = resolveView(viewConfig, viewerState);
  // WebAssembly memory only grows, so a fresh instance per picture keeps one dense model from holding it.
  const raster = (await WebAssembly.instantiate(module)).exports as unknown as RasterExports;
  const place = (bytes: Uint8Array) => {
    const pointer = raster.allocate(bytes.byteLength) >>> 0;
    new Uint8Array(raster.memory.buffer, pointer, bytes.byteLength).set(bytes);
    return pointer;
  };
  const viewBytes = new TextEncoder().encode(JSON.stringify(view));
  const output = raster.draw(place(geometry), geometry.byteLength, place(viewBytes), viewBytes.byteLength, place(environment), environment.byteLength) >>> 0;
  const [ok, width, height, data, length] = new Uint32Array(raster.memory.buffer, output, 5) as unknown as [number, number, number, number, number];
  const result = new Uint8Array(raster.memory.buffer, data, length);
  if (!ok) throw new Error(new TextDecoder().decode(result));
  return { pixels: result.slice(), width, height, background };
};
