import type { Viewer3DStudio } from "../types/elements";

export type StudioFinish = Pick<Viewer3DStudio, "metalness" | "roughness">;

interface StudioMaterial {
  metalness: number;
  roughness: number;
  transmission: number;
}

/** The part of three-cad-viewer's `NestedGroup` that holds the Studio materials. */
export interface StudioMaterials {
  /** Keyed by "render material:color:opacity"; the first is empty for parts without one. */
  _studioMaterialCache: Map<string, StudioMaterial>;
  enterStudioMode: (...args: unknown[]) => Promise<unknown>;
}

const finished = new WeakSet<StudioMaterials>();

/** Clear parts stay polished, and parts with a render material keep its own finish. */
export const paintStudioFinish = (group: StudioMaterials, { metalness, roughness }: StudioFinish): void => {
  for (const [key, material] of group._studioMaterialCache) {
    if (key.startsWith(":") && !material.transmission) Object.assign(material, { metalness, roughness });
  }
};

/** Keeps the finish on the materials that the viewer makes whenever it shows or rebuilds Studio. */
export const keepStudioFinish = (group: StudioMaterials, getFinish: () => StudioFinish): void => {
  if (finished.has(group)) return;
  finished.add(group);
  const enter = group.enterStudioMode;
  group.enterStudioMode = async (...args) => {
    const result = await enter.apply(group, args);
    paintStudioFinish(group, getFinish());
    return result;
  };
};
