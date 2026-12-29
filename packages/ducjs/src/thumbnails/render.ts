import type {
  DucExternalFiles,
  ExternalFilesData,
} from "../types";
import type { DucModelElement } from "../types/elements";
import { getModelThumbnailBoundsUpdate } from "./bounds";
import { parseModelArtifactPayload, readPersistedModelArtifact } from "./modelOutputArtifact";
import { drawModelGeometry, loadModelRaster } from "./modelRaster";
import { encodePng, fillBehind, type Pixels } from "./pixels";
import { readStudioEnvironmentFile } from "../utils/studioEnvironment";
import { loadStudioEnvironment } from "./studioEnvironment";
import { tessellateModelElement } from "./tessellator";
import type {
  ModelThumbnailInput,
  ModelThumbnailResult,
  ModelViewConfig,
} from "./types";

type ImageFormat = ModelThumbnailResult["format"];

export interface RenderThumbnailOptions {
  /** Limit for running a model's Python code. */
  timeoutMs?: number;
  files?: DucExternalFiles;
  filesData?: ExternalFilesData;
  ducPath?: string;
  ducpyDir?: string;
  shapes?: unknown;
  format?: ImageFormat;
  viewConfig?: ModelViewConfig;
  /** Encodes WebP and JPEG where the runtime has no `OffscreenCanvas`, such as Node.js. */
  encodeImage?: (image: Pixels, format: ImageFormat) => Uint8Array | Promise<Uint8Array>;
}

const encodeImage = async (image: Pixels, format: ImageFormat, options: RenderThumbnailOptions): Promise<Uint8Array> => {
  if (options.encodeImage) return options.encodeImage(image, format);
  if (format === "png") return encodePng(image);
  if (typeof OffscreenCanvas === "undefined") throw new Error(`${format.toUpperCase()} thumbnails require an image encoder`);
  const canvas = new OffscreenCanvas(image.width, image.height);
  canvas.getContext("2d")!.putImageData(new ImageData(new Uint8ClampedArray(image.pixels), image.width, image.height), 0, 0);
  const blob = await canvas.convertToBlob({ type: `image/${format}`, quality: 0.9 });
  return new Uint8Array(await blob.arrayBuffer());
};

const DRAWING_KINDS = ["image", "svg", "pdf", "table", "xlsx", "dxf", "dwg", "dwf"];

const isDrawingKind = (kind?: string | null) => DRAWING_KINDS.includes(kind?.toLowerCase() ?? "");

const drawingError = (kind: string) =>
  new Error(`ducjs draws thumbnails of 3D models only. Use ducpdf for ${kind.toUpperCase()} outputs.`);

/**
 * Renders a thumbnail or frame of a 3D model from a view configuration, drawn on the CPU by
 * `model-raster`. 2D drawings belong to `ducpdf`.
 */
export async function renderModelViewThumbnail(
  input: ModelThumbnailInput,
  options: RenderThumbnailOptions = {},
): Promise<ModelThumbnailResult> {
  const format = input.format ?? options.format ?? "png";
  if (isDrawingKind(input.modelType)) throw drawingError(input.modelType!);
  if (!input.shapes) throw new Error("A model thumbnail needs 3D shapes");

  const started = Date.now();
  const [module, environment] = await Promise.all([loadModelRaster(), loadStudioEnvironment(input.viewConfig, input.viewerState,
    (fileId) => readStudioEnvironmentFile(fileId, options.files, options.filesData))]);
  const geometry = input.shapes instanceof Uint8Array ? input.shapes : new TextEncoder().encode(JSON.stringify(input.shapes));
  const image = await drawModelGeometry(module, geometry, input.viewConfig, input.viewerState, { environment });
  if (image.background !== "transparent") fillBehind(image, image.background);
  else if (format === "jpeg") fillBehind(image, "#ffffff");
  const data = await encodeImage(image, format, options);
  return {
    data,
    base64: Buffer.from(data).toString("base64"),
    format,
    width: image.width,
    height: image.height,
    renderTimeMs: Date.now() - started,
    glRenderer: "model-raster",
    backend: "cpu",
  };
}

/**
 * Generates and returns thumbnail image bytes for a DucModelElement.
 */
export async function renderModelElementThumbnail(
  element: DucModelElement,
  options: RenderThumbnailOptions & { viewConfig?: ModelViewConfig } = {},
): Promise<Uint8Array> {
  const result = await renderModelElementThumbnailWithResult(element, options);
  return result.data;
}

/**
 * Generates and returns a detailed thumbnail result including proportional bounds update.
 * Thumbnails are ALWAYS rendered fresh from the model data.
 */
export async function renderModelElementThumbnailWithResult(
  element: DucModelElement,
  options: RenderThumbnailOptions & { viewConfig?: ModelViewConfig } = {},
): Promise<ModelThumbnailResult> {
  const artifact = readPersistedModelArtifact(element, options.files, options.filesData);
  const drawingKind = [artifact?.envelope.renderer, element.modelType].find(isDrawingKind);
  if (drawingKind) throw drawingError(drawingKind);

  let shapes =
    options.shapes ??
    (element as unknown as { shapes?: unknown }).shapes ??
    (artifact && (artifact.envelope.renderer === "parametric" || artifact.preview) ? JSON.parse(new TextDecoder().decode(artifact.preview || artifact.data)) : undefined);

  let tessellationError: string | undefined;
  if (!shapes) {
    const tessellated = await tessellateModelElement(element, {
      ducPath: options.ducPath,
      files: options.files,
      filesData: options.filesData,
      ducpyDir: options.ducpyDir,
      timeoutMs: Math.max(options.timeoutMs ?? 120000, 120000),
    }).catch((error) => {
      const code =
        error && typeof error === "object" && "code" in error && typeof error.code === "string"
          ? error.code
          : undefined;
      tessellationError = code && /^[A-Z0-9_]{1,32}$/.test(code)
        ? `process error ${code}`
        : "tessellation process failed";
      return null;
    });
    if (tessellated?.kind === "model-artifact") throw drawingError(parseModelArtifactPayload(tessellated.rawPayload).envelope.renderer);
    if (tessellated?.dxf) throw drawingError("dxf");
    shapes = tessellated?.shapes;
  }

  if (!shapes) {
    const failureDetails = tessellationError ? ` (tessellation failed: ${tessellationError})` : "";
    throw new Error(
      `Unable to render thumbnail for model element '${element.id}': no 3D geometry shapes available${failureDetails}.`,
    );
  }

  const result = await renderModelViewThumbnail(
    {
      modelType: element.modelType,
      viewerState: element.viewerState,
      viewConfig: options.viewConfig,
      shapes,
      pythonCode: element.code,
      format: options.format ?? options.viewConfig?.format,
    },
    options,
  );

  const boundsUpdate = getModelThumbnailBoundsUpdate(
    element,
    result.width,
    result.height,
  );

  return {
    ...result,
    boundsUpdate,
  };
}

/**
 * Updates a DucModelElement with a newly generated thumbnail buffer and optional bounds update.
 */
export async function updateModelElementThumbnail(
  element: DucModelElement,
  options: RenderThumbnailOptions & { viewConfig?: ModelViewConfig } = {},
): Promise<DucModelElement> {
  const result = await renderModelElementThumbnailWithResult(element, options);
  return {
    ...element,
    thumbnail: result.data,
    ...(result.boundsUpdate ?? {}),
  };
}
