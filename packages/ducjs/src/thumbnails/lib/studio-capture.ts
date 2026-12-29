import { Vector3, type Box3 } from "three";
import type { Viewer } from "three-cad-viewer";
import type { Viewer3DStudio } from "../../types";
import {
  applyViewerStudioSettings,
  enterViewerStudio,
  getViewerStudioLight,
  loadViewerStudioEnvironment,
} from "../../utils/viewerStudioMode";

type ViewerInstance = InstanceType<typeof Viewer>;

/** Longest shadow to keep in frame, relative to the model's height. */
const MAX_SHADOW_LENGTH = 1.5;

/**
 * Prepares a hidden viewer for a Studio image and returns the function that switches it to
 * Studio. The environment is needed before framing, because it decides where the shadow falls.
 */
export const prepareStudioCapture = async (
  viewer: ViewerInstance,
  studio: Viewer3DStudio,
  resumeFrames: () => void,
): Promise<() => Promise<void>> => {
  // Environment maps are made by rendering, so frames cannot stay deferred. The viewer's own
  // repaints are held back instead.
  const paintGuard = viewer as unknown as { _suppressUpdate: boolean };
  paintGuard._suppressUpdate = true;
  resumeFrames();
  await applyViewerStudioSettings(viewer, { ...studio, background: "transparent" });
  await loadViewerStudioEnvironment(viewer);
  return async () => {
    await enterViewerStudio(viewer);
    paintGuard._suppressUpdate = false;
  };
};

/** Grows the bounds so that the shadow on the floor is not cut off by the edge of the image. */
export const includeStudioShadow = (viewer: ViewerInstance, bounds: Box3): void => {
  const light = getViewerStudioLight(viewer);
  if (!light) return;

  const direction = new Vector3(...light);
  const up = viewer.state.get("up") === "Z" ? new Vector3(0, 0, 1) : new Vector3(0, 1, 0);
  const elevation = direction.dot(up);
  if (elevation <= 0) return;

  const offset = direction.addScaledVector(up, -elevation).divideScalar(-elevation);
  offset.clampLength(0, MAX_SHADOW_LENGTH);
  const height = bounds.max.clone().sub(bounds.min).dot(up);
  const floor = bounds.min.clone();
  const { min, max } = bounds.clone();
  for (const x of [min.x, max.x]) {
    for (const y of [min.y, max.y]) {
      for (const z of [min.z, max.z]) {
        const corner = new Vector3(x, y, z);
        corner.addScaledVector(up, floor.dot(up) - corner.dot(up));
        bounds.expandByPoint(corner.addScaledVector(offset, height));
      }
    }
  }
};
