interface FrameRenderer {
  render: (scene: any, camera: any) => void;
}

/**
 * Hold back a renderer's frames while a scene is being prepared, and return a function that
 * lets them through again.
 *
 * Every viewer setter repaints the whole scene. A software renderer queues each of those frames
 * and the capture waits for all of them, so a dense model would be drawn about ten times to
 * keep only the last image. World matrices are still updated because camera fitting reads them.
 */
export const deferFrames = (renderer: FrameRenderer): (() => void) => {
  const render = renderer.render;
  renderer.render = (scene, camera) => {
    scene.updateMatrixWorld();
    if (!camera.parent) camera.updateMatrixWorld();
  };
  return () => { renderer.render = render; };
};
