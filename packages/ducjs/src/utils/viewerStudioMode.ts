import type { Viewer3DStudio } from "../types/elements";
import { DEFAULT_VIEWER_STUDIO, resolveViewerStudio } from "./viewerStudio";
import { keepStudioFinish, paintStudioFinish, type StudioFinish, type StudioMaterials } from "./viewerStudioFinish";

type StudioSettings = Omit<Viewer3DStudio, "active">;
/** Settings that three-cad-viewer has itself; it fixes the finish. */
type ViewerSettings = Omit<StudioSettings, keyof StudioFinish>;

interface StudioEnvironments {
  use4kEnvMaps: boolean;
  setUse4kEnvMaps: (enabled: boolean, name: string, renderer: unknown) => Promise<unknown>;
  loadEnvironment: (name: string, renderer: unknown) => Promise<unknown>;
  getLightDetection: (name: string) => { lights: Array<{ direction: [number, number, number] }> } | null;
}

/** The parts of three-cad-viewer's `Viewer` that Studio mode uses. */
interface StudioViewer {
  isStudioActive: boolean;
  renderer: unknown;
  envManager: StudioEnvironments;
  state: { get: (key: string) => unknown };
  rendered: { nestedGroup: StudioMaterials & { leaveStudioMode: () => void } };
  render: (...args: unknown[]) => unknown;
  update: (updateMarker: boolean, notify?: boolean) => void;
  enterStudioMode: () => Promise<void>;
  leaveStudioMode: () => void;
}

interface StudioSession {
  wanted: boolean;
  /** Counts exits, so an entry still loading can tell that it was cancelled. */
  exits: number;
  environment: string | null;
  finish: StudioFinish;
  entering: Promise<void> | null;
}

const STATE_KEYS: Record<keyof ViewerSettings, string> = {
  environment: "studioEnvironment",
  envIntensity: "studioEnvIntensity",
  envRotation: "studioEnvRotation",
  highResEnvironment: "studio4kEnvMaps",
  background: "studioBackground",
  toneMapping: "studioToneMapping",
  exposure: "studioExposure",
  textureMapping: "studioTextureMapping",
  shadowIntensity: "studioShadowIntensity",
  shadowSoftness: "studioShadowSoftness",
  aoIntensity: "studioAOIntensity",
};

const SETTERS: Record<keyof ViewerSettings, string> = {
  environment: "setStudioEnvironment",
  envIntensity: "setStudioEnvIntensity",
  envRotation: "setStudioEnvRotation",
  highResEnvironment: "setStudio4kEnvMaps",
  background: "setStudioBackground",
  toneMapping: "setStudioToneMapping",
  exposure: "setStudioExposure",
  textureMapping: "setStudioTextureMapping",
  shadowIntensity: "setStudioShadowIntensity",
  shadowSoftness: "setStudioShadowSoftness",
  aoIntensity: "setStudioAOIntensity",
};

const sessions = new WeakMap<object, StudioSession>();

const asStudioViewer = (viewer: unknown): StudioViewer => viewer as StudioViewer;

const isShowingStudio = (viewer: StudioViewer): boolean => {
  try {
    return viewer.isStudioActive;
  } catch {
    return false;
  }
};

const readSetting = (viewer: StudioViewer, key: keyof ViewerSettings): unknown => {
  try {
    return viewer.state.get(STATE_KEYS[key]);
  } catch {
    return undefined;
  }
};

const openSession = (viewer: StudioViewer): StudioSession => {
  const existing = sessions.get(viewer);
  if (existing) return existing;

  const session: StudioSession = {
    wanted: false,
    exits: 0,
    environment: null,
    finish: { metalness: DEFAULT_VIEWER_STUDIO.metalness, roughness: DEFAULT_VIEWER_STUDIO.roughness },
    entering: null,
  };
  sessions.set(viewer, session);

  // A new scene starts with CAD materials and lights while the viewer still counts itself as in
  // Studio, so Studio is left for the old scene and entered again for the new one.
  const render = viewer.render;
  viewer.render = (...args) => {
    const resume = session.wanted;
    leaveViewerStudio(viewer);
    const result = render.apply(viewer, args);
    if (resume) void enterViewerStudio(viewer);
    return result;
  };
  return session;
};

/** Loads the environment before the scene changes, so slow downloads never show a half-lit model. */
const loadEnvironment = async (viewer: StudioViewer, name: string): Promise<void> => {
  const environments = viewer.envManager;
  const highRes = Boolean(readSetting(viewer, "highResEnvironment"));
  try {
    if (highRes !== environments.use4kEnvMaps) await environments.setUse4kEnvMaps(highRes, name, viewer.renderer);
    else await environments.loadEnvironment(name, viewer.renderer);
  } catch {
    // The viewer was disposed while loading; entering Studio then does nothing.
  }
};

export const loadViewerStudioEnvironment = (viewer: unknown): Promise<void> => (
  loadEnvironment(asStudioViewer(viewer), readViewerStudio(viewer).environment)
);

const enterWhileWanted = async (viewer: StudioViewer, session: StudioSession): Promise<void> => {
  while (session.wanted && !isShowingStudio(viewer)) {
    const { exits } = session;
    await loadViewerStudioEnvironment(viewer);
    if (session.exits !== exits) continue;

    keepStudioFinish(viewer.rendered.nestedGroup, () => session.finish);
    await viewer.enterStudioMode();
    if (isShowingStudio(viewer)) return;
    try {
      viewer.rendered.nestedGroup.leaveStudioMode();
    } catch {
      // The scene was removed while Studio was loading.
    }
    if (session.exits === exits) session.wanted = false;
  }
};

/** Shows Studio mode. Resolves once its first frame is ready, or once the entry was cancelled. */
export const enterViewerStudio = (viewer: unknown): Promise<void> => {
  const target = asStudioViewer(viewer);
  const session = openSession(target);
  session.wanted = true;
  session.entering ??= enterWhileWanted(target, session).finally(() => {
    session.entering = null;
  });
  return session.entering;
};

export const leaveViewerStudio = (viewer: unknown): void => {
  const target = asStudioViewer(viewer);
  const session = sessions.get(target);
  if (!session) return;
  session.wanted = false;
  session.exits += 1;
  if (isShowingStudio(target)) target.leaveStudioMode();
};

/** Whether Studio mode is on or still loading. */
export const isViewerStudioOn = (viewer: unknown): boolean => (
  Boolean(viewer) && Boolean(sessions.get(viewer as object)?.wanted)
);

/**
 * Shows another environment. Loading one can take seconds, and the viewer would show whichever
 * download finished last, so only the newest choice is passed on.
 */
const selectEnvironment = async (viewer: StudioViewer, name: string): Promise<void> => {
  const session = openSession(viewer);
  session.environment = name;
  const setter = (viewer as unknown as Record<string, (value: unknown) => void>)[SETTERS.environment];
  if (!isShowingStudio(viewer)) {
    setter?.(name);
    return;
  }
  await loadEnvironment(viewer, name);
  if (session.environment === name) setter?.(name);
  else if (session.environment) await loadEnvironment(viewer, session.environment);
};

const selectFinish = (viewer: StudioViewer, settings: Partial<StudioSettings>): void => {
  const current = readViewerStudio(viewer);
  const { metalness = current.metalness, roughness = current.roughness } = settings;
  if (metalness === current.metalness && roughness === current.roughness) return;
  const session = openSession(viewer);
  session.finish = { metalness, roughness };
  if (!isShowingStudio(viewer)) return;
  paintStudioFinish(viewer.rendered.nestedGroup, session.finish);
  viewer.update(true, false);
};

/** Applies Studio settings without turning the mode on or off. Resolves once they are loaded. */
export const applyViewerStudioSettings = async (
  viewer: unknown,
  settings: Partial<StudioSettings>,
): Promise<void> => {
  const target = asStudioViewer(viewer);
  let environment: Promise<void> | undefined;
  for (const key of Object.keys(SETTERS) as Array<keyof ViewerSettings>) {
    const value = settings[key];
    if (value === undefined || value === readViewerStudio(viewer)[key]) continue;
    if (key === "environment") environment = selectEnvironment(target, value as string);
    else (viewer as Record<string, (value: unknown) => void>)[SETTERS[key]]?.(value);
  }
  selectFinish(target, settings);
  await environment;
};

export const readViewerStudio = (viewer: unknown): Viewer3DStudio => {
  if (!viewer) return { ...DEFAULT_VIEWER_STUDIO };
  const target = asStudioViewer(viewer);
  const settings: Record<string, unknown> = { active: isViewerStudioOn(viewer) };
  for (const key of Object.keys(STATE_KEYS) as Array<keyof ViewerSettings>) settings[key] = readSetting(target, key);
  const session = sessions.get(target);
  settings.environment = session?.environment ?? settings.environment;
  return resolveViewerStudio(settings, session?.finish);
};

/**
 * Direction towards the light that casts the Studio shadows, in scene coordinates, or null when
 * the current settings cast none. Known once the environment is loaded.
 */
export const getViewerStudioLight = (viewer: unknown): [number, number, number] | null => {
  const target = asStudioViewer(viewer);
  const { environment, envRotation, shadowIntensity } = readViewerStudio(viewer);
  const light = shadowIntensity > 0 ? target.envManager.getLightDetection(environment)?.lights[0] : undefined;
  if (!light) return null;

  const [x, y, z] = light.direction;
  const angle = (envRotation * Math.PI) / 180;
  const [cos, sin] = [Math.cos(angle), Math.sin(angle)];
  if (target.state.get("up") !== "Z") return [x * cos + z * sin, y, -x * sin + z * cos];
  return [x * cos + z * sin, x * sin - z * cos, y];
};
