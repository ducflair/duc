import { GLSL3, Mesh, OrthographicCamera, PlaneGeometry, RGBAFormat, FloatType, Scene, RawShaderMaterial, WebGLRenderTarget, type Texture } from "three";
import { Display, Viewer } from "three-cad-viewer";
import { answer } from "../page";
import { LEVELS } from "./levels";

const sampler = `precision highp float;
precision highp int;
uniform samplerCube light;
uniform float level;
uniform int face;
uniform float size;
out vec4 color;

vec3 direction(vec2 at) {
  vec2 p = at / size * 2.0 - 1.0;
  if (face == 0) return vec3(1.0, -p.y, -p.x);
  if (face == 1) return vec3(-1.0, -p.y, p.x);
  if (face == 2) return vec3(p.x, 1.0, p.y);
  if (face == 3) return vec3(p.x, -1.0, -p.y);
  if (face == 4) return vec3(p.x, -p.y, 1.0);
  return vec3(-p.x, -p.y, -1.0);
}

void main() {
  color = vec4(textureLod(light, direction(gl_FragCoord.xy), level).rgb, 1.0);
}`;

const bake = async () => {
  const container = document.body.appendChild(document.createElement("div"));
  const options = { cadWidth: 64, height: 64, treeWidth: 0, tools: false, glass: true, theme: "light" };
  const viewer = new Viewer(new Display(container, options as never), options as never, () => undefined, null, false) as unknown as {
    renderer: import("three").WebGLRenderer;
    envManager: { loadEnvironment: (name: string, renderer: unknown) => Promise<Texture> };
  };
  const { renderer } = viewer;
  const light = await viewer.envManager.loadEnvironment("studio", renderer);
  if (light.mipmaps?.length !== 9) throw new Error(`Expected 9 blur levels, found ${light.mipmaps?.length}`);

  const uniforms = { light: { value: light }, level: { value: 0 }, face: { value: 0 }, size: { value: 0 } };
  const material = new RawShaderMaterial({
    glslVersion: GLSL3, uniforms, fragmentShader: sampler, depthTest: false,
    vertexShader: "in vec3 position; void main() { gl_Position = vec4(position.xy, 0.0, 1.0); }",
  });
  const scene = new Scene().add(new Mesh(new PlaneGeometry(2, 2), material));
  scene.children[0].frustumCulled = false;
  const values: number[] = [];
  for (const { level, size } of LEVELS) {
    const target = new WebGLRenderTarget(size, size, { type: FloatType, format: RGBAFormat, depthBuffer: false });
    for (let face = 0; face < 6; face++) {
      Object.assign(uniforms.level, { value: level });
      Object.assign(uniforms.face, { value: face });
      Object.assign(uniforms.size, { value: size });
      renderer.setRenderTarget(target);
      renderer.render(scene, new OrthographicCamera());
      const pixels = new Float32Array(size * size * 4);
      renderer.readRenderTargetPixels(target, 0, 0, size, size, pixels);
      for (let i = 0; i < pixels.length; i += 4) {
        const [red, green, blue] = pixels.subarray(i, i + 3);
        if (Math.max(Math.abs(red - green), Math.abs(red - blue)) > red * 0.01 + 1e-3) throw new Error("The studio light is not grey");
        values.push(red);
      }
    }
    target.dispose();
  }
  return new Uint8Array(new Float32Array(values).buffer);
};

answer(bake);
