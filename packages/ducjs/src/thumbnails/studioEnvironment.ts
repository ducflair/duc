import type { Viewer3DState } from "../types/elements";
import {
  MAX_STUDIO_ENVIRONMENT_BYTES,
  findStudioEnvironmentProblem,
  isStudioEnvironmentFileId,
  isStudioEnvironmentPreset,
} from "../utils/studioEnvironment";
import { resolveModelViewConfig } from "./cameraPresets";
import type { ModelViewConfig } from "./types";

const TIMEOUT_MS = 30_000;

type ReadFile = (fileId: string) => Uint8Array | undefined | null | Promise<Uint8Array | undefined | null>;

const downloadPreset = async (name: string, highRes: boolean): Promise<Uint8Array> => {
  const size = highRes ? "4k" : "2k";
  const response = await fetch(`https://dl.polyhaven.org/file/ph-assets/HDRIs/hdr/${size}/${name}_${size}.hdr`, {
    redirect: "error",
    signal: AbortSignal.timeout(TIMEOUT_MS),
  });
  if (!response.ok || !response.body) throw new Error(`HTTP ${response.status}`);
  const chunks: Uint8Array[] = [];
  let length = 0;
  for await (const chunk of response.body as unknown as AsyncIterable<Uint8Array>) {
    length += chunk.byteLength;
    if (length > MAX_STUDIO_ENVIRONMENT_BYTES) throw new Error("the download is too large");
    chunks.push(chunk);
  }
  const bytes = new Uint8Array(length);
  let offset = 0;
  for (const chunk of chunks) {
    bytes.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return bytes;
};

/**
 * The panorama that lights a view in Studio mode: a preset downloaded by name, or a file of the
 * drawing read with `readFile`. Undefined when the view needs none or it cannot be used, which
 * leaves the built-in studio, as in the 3D viewer.
 */
export const loadStudioEnvironment = async (
  viewConfig?: ModelViewConfig,
  viewerState?: Viewer3DState | null,
  readFile?: ReadFile,
): Promise<Uint8Array | undefined> => {
  const { studio } = resolveModelViewConfig(viewConfig, viewerState);
  if (!studio.active) return undefined;
  const { environment } = studio;
  try {
    let bytes: Uint8Array | undefined | null;
    if (isStudioEnvironmentPreset(environment)) bytes = await downloadPreset(environment, studio.highResEnvironment);
    else if (isStudioEnvironmentFileId(environment)) bytes = await readFile?.(environment);
    else return undefined;
    if (!bytes) throw new Error("the file is missing");
    const problem = findStudioEnvironmentProblem(bytes);
    if (problem) throw new Error(`invalid ${problem}`);
    return bytes;
  } catch (error) {
    console.error(`Studio environment ${environment} is unavailable:`, error);
    return undefined;
  }
};
