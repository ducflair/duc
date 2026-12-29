import type { Viewer3DState } from "../types/elements";
import { resolveModelViewConfig } from "./cameraPresets";
import type { ModelViewConfig } from "./types";

/** The 3D viewer's environments, under the names Poly Haven gives them. */
const POLY_HAVEN = new Set([
  "studio_small_08",
  "studio_small_03",
  "white_studio_05",
  "white_studio_03",
  "photo_studio_01",
  "studio_small_09",
  "cyclorama_hard_light",
  "canary_wharf",
  "kiara_1_dawn",
  "empty_warehouse_01",
  "san_giuseppe_bridge",
]);
const TIMEOUT_MS = 30_000;

const panoramaUrl = (environment: string, highRes: boolean) => {
  const size = highRes ? "4k" : "2k";
  if (POLY_HAVEN.has(environment)) return `https://dl.polyhaven.org/file/ph-assets/HDRIs/hdr/${size}/${environment}_${size}.hdr`;
  return environment.startsWith("https://") ? environment : null;
};

/**
 * Downloads the panorama that lights a view in Studio mode. Undefined when the view needs none or it
 * cannot be reached, which leaves the built-in studio, as in the 3D viewer.
 */
export const loadStudioEnvironment = async (viewConfig?: ModelViewConfig, viewerState?: Viewer3DState | null): Promise<Uint8Array | undefined> => {
  const { studio } = resolveModelViewConfig(viewConfig, viewerState);
  const url = studio.active ? panoramaUrl(studio.environment, studio.highResEnvironment) : null;
  if (!url) return undefined;
  try {
    const response = await fetch(url, { signal: AbortSignal.timeout(TIMEOUT_MS) });
    if (!response.ok) throw new Error(`HTTP ${response.status}`);
    return new Uint8Array(await response.arrayBuffer());
  } catch (error) {
    console.error(`Studio environment ${studio.environment} is unavailable:`, error);
    return undefined;
  }
};
