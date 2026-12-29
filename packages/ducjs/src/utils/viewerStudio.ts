import type { Viewer3DStudio } from "../types/elements";
import { isStudioEnvironment } from "./studioEnvironment";

export const DEFAULT_VIEWER_STUDIO: Viewer3DStudio = {
  active: false,
  environment: "studio",
  envIntensity: 1,
  envRotation: 0,
  highResEnvironment: false,
  background: "transparent",
  toneMapping: "neutral",
  exposure: 1,
  textureMapping: "parametric",
  shadowIntensity: 0.5,
  shadowSoftness: 0.2,
  aoIntensity: 0.5,
  metalness: 0,
  roughness: 0.4,
};

/** Completes partial or missing Studio settings, dropping values of the wrong type and environments that may not be loaded. */
export const resolveViewerStudio = (...layers: unknown[]): Viewer3DStudio => {
  const resolved: Record<string, unknown> = { ...DEFAULT_VIEWER_STUDIO };
  for (const layer of layers) {
    if (!layer || typeof layer !== "object") continue;
    for (const [key, fallback] of Object.entries(DEFAULT_VIEWER_STUDIO)) {
      const value = (layer as Record<string, unknown>)[key];
      if (key === "environment" && !isStudioEnvironment(value)) continue;
      if (typeof value === typeof fallback && (typeof value !== "number" || Number.isFinite(value))) resolved[key] = value;
    }
  }
  return resolved as Viewer3DStudio;
};
