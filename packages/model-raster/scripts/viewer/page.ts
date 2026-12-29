import { renderOffscreenModelThumbnail } from "../../../ducjs/src/thumbnails/lib/offscreen-model-thumbnail";
import { answer } from "../page";

answer(async ({ shapes, config }) => {
  const viewerState = {
    camera: { ...config.camera, up: config.upAxis }, display: config.display, material: config.material,
    clipping: config.clipping, explode: config.explode, zebra: config.zebra, studio: config.studio,
  };
  const capture = await renderOffscreenModelThumbnail({
    shapes, viewerState, hasExplicitCamera: config.hasExplicitCamera, width: config.width, height: config.height,
    trimTransparentBounds: config.trimTransparentBounds, targetLongEdge: config.targetLongEdge,
  } as never);
  if (!capture?.data.length) throw new Error("The viewer drew nothing");
  return capture.data;
});
