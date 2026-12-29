import type { DucExternalFiles, ExternalFileId } from "../types";

/** Poly Haven panoramas that the 3D viewer and the thumbnail renderers download by name. */
export const STUDIO_ENVIRONMENT_PRESETS = [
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
] as const;

/** Marks a model's file as lighting, so that it is never taken for an input of the model. */
export const STUDIO_ENVIRONMENT_FILE_PREFIX = "studio_environment_";
export const STUDIO_ENVIRONMENT_MIME_TYPE = "image/vnd.radiance";
export const MAX_STUDIO_ENVIRONMENT_BYTES = 32 * 1024 * 1024;
export const MAX_STUDIO_ENVIRONMENT_WIDTH = 4096;
export const MAX_STUDIO_ENVIRONMENT_HEIGHT = 2048;

const MAX_HEADER_BYTES = 16 * 1024;
const FILE_ID = new RegExp(`^${STUDIO_ENVIRONMENT_FILE_PREFIX}[\\w-]{1,100}$`);

export const isStudioEnvironmentFileId = (value: unknown): boolean => (
  typeof value === "string" && FILE_ID.test(value)
);

export const isStudioEnvironmentPreset = (value: unknown): boolean => (
  (STUDIO_ENVIRONMENT_PRESETS as readonly unknown[]).includes(value)
);

/**
 * Whether Studio mode may use this environment. A drawing decides what the computers of everyone who
 * opens it load, so addresses are never accepted: only known names and files stored in the drawing.
 */
export const isStudioEnvironment = (value: unknown): boolean => (
  value === "studio" || value === "none" || isStudioEnvironmentPreset(value) || isStudioEnvironmentFileId(value)
);

export type StudioEnvironmentProblem = "format" | "size" | "dimensions";

/**
 * Checks a Radiance HDR file by its header, before anything is allocated for its pixels.
 * Returns what is wrong with it, or null when it can be used.
 */
export const findStudioEnvironmentProblem = (bytes: Uint8Array): StudioEnvironmentProblem | null => {
  if (bytes.byteLength > MAX_STUDIO_ENVIRONMENT_BYTES) return "size";
  const lines = new TextDecoder("latin1").decode(bytes.subarray(0, MAX_HEADER_BYTES)).split("\n");
  if (!lines[0]?.startsWith("#?")) return "format";
  const end = lines.findIndex((line) => line.trim() === "");
  const header = lines.slice(1, end);
  // Decoders differ on where they look for the size, so it may appear only in its proper place.
  if (end < 0 || header.some((line) => /^\s*[-+][XY]\s/.test(line))) return "format";
  if (!header.some((line) => /^\s*FORMAT=32-bit_rle_rgbe\s*$/.test(line))) return "format";
  const size = /^\s*-Y\s+(\d+)\s+\+X\s+(\d+)\s*$/.exec(lines[end + 1] ?? "");
  if (!size || end + 2 >= lines.length) return "format";
  const [height, width] = [Number(size[1]), Number(size[2])];
  if (!height || !width) return "format";
  return width > MAX_STUDIO_ENVIRONMENT_WIDTH || height > MAX_STUDIO_ENVIRONMENT_HEIGHT ? "dimensions" : null;
};

/** The bytes of an uploaded environment among a drawing's files. */
export const readStudioEnvironmentFile = (
  environment: string,
  files?: DucExternalFiles | null,
  filesData?: Record<string, Uint8Array> | null,
): Uint8Array | undefined => {
  const revision = isStudioEnvironmentFileId(environment) ? files?.[environment as ExternalFileId]?.activeRevisionId : undefined;
  return revision ? filesData?.[revision] : undefined;
};
