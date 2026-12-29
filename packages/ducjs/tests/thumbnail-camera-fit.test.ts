import { expect, test } from "bun:test";
import * as THREE from "three";
import { fitThreeCadViewerCameraToVisibleScene } from "../src/thumbnails/lib/thumbnail-camera-fit";

const fit = (withSectionCaps: boolean, aspect: number) => {
  const rootGroup = new THREE.Group();
  rootGroup.add(new THREE.Mesh(new THREE.BoxGeometry(10, 10, 10)));
  if (withSectionCaps) {
    const caps = new THREE.Group();
    caps.name = "PlaneMeshes";
    caps.add(new THREE.Mesh(new THREE.PlaneGeometry(400, 400)));
    rootGroup.add(caps);
  }
  const camera = new THREE.OrthographicCamera(-50, 50, 50, -50);
  camera.position.set(0, -100, 0);
  const viewer = {
    update() {},
    rendered: {
      nestedGroup: { rootGroup },
      camera: { getCamera: () => camera, target: new THREE.Vector3() },
      controls: { target: new THREE.Vector3() },
    },
  };
  expect(fitThreeCadViewerCameraToVisibleScene(viewer as any, aspect)).toBe(true);
  return { width: camera.right - camera.left, height: camera.top - camera.bottom };
};

test("section cut planes do not widen the frame", () => {
  expect(fit(true, 1)).toEqual(fit(false, 1));
  expect(fit(true, 1).height).toBeCloseTo(10.8);
});

test("the frame follows the requested image shape", () => {
  const { width, height } = fit(false, 2);
  expect(width / height).toBeCloseTo(2);
});
