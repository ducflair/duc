import readline from "readline";
import {
  renderModelViewThumbnail,
  type RenderThumbnailOptions,
} from "./render";
import { loadModelRaster } from "./modelRaster";
import type {
  ThumbnailWorkerRequest,
  ThumbnailWorkerResponse,
} from "./types";

export interface WorkerServerOptions extends RenderThumbnailOptions {
  stdin?: NodeJS.ReadableStream;
  stdout?: NodeJS.WritableStream;
}

/**
 * Runs a persistent thumbnail rendering server over stdin/stdout using JSON lines.
 * Rust programs can use the `model-raster` crate directly instead.
 */
export async function runThumbnailWorkerServer(
  options: WorkerServerOptions = {},
): Promise<void> {
  const inputStream = options.stdin ?? process.stdin;
  const outputStream = options.stdout ?? process.stdout;

  // Compile the renderer before the first request
  loadModelRaster().catch((err) => {
    // Stderr logging for diagnostics without corrupting stdout JSON protocol
    console.error("[ThumbnailWorker] Cannot load the renderer:", err);
  });

  const rl = readline.createInterface({
    input: inputStream,
    terminal: false,
  });

  const sendResponse = (response: ThumbnailWorkerResponse) => {
    outputStream.write(`${JSON.stringify(response)}\n`);
  };

  rl.on("line", async (line: string) => {
    const trimmed = line.trim();
    if (!trimmed) return;

    let req: ThumbnailWorkerRequest;
    try {
      req = JSON.parse(trimmed) as ThumbnailWorkerRequest;
    } catch (err) {
      sendResponse({
        id: "unknown",
        ok: false,
        error: `Invalid JSON request: ${err instanceof Error ? err.message : String(err)}`,
      });
      return;
    }

    if (req.action === "ping") {
      sendResponse({ id: req.id, ok: true });
      return;
    }

    if (req.action === "shutdown") {
      sendResponse({ id: req.id, ok: true });
      process.exit(0);
      return;
    }

    if (req.action === "render") {
      try {
        let input = req.input;
        if (!input && req.element) {
          input = {
            modelType: req.element.modelType,
            viewerState: req.element.viewerState,
            viewConfig: req.viewConfig,
          };
        }

        if (!input) {
          sendResponse({
            id: req.id,
            ok: false,
            error: "Missing input or element in render request.",
          });
          return;
        }

        const renderRes = await renderModelViewThumbnail(input, options);

        sendResponse({
          id: req.id,
          ok: true,
          result: {
            base64: renderRes.base64,
            format: renderRes.format,
            width: renderRes.width,
            height: renderRes.height,
            renderTimeMs: renderRes.renderTimeMs,
          },
        });
      } catch (err) {
        sendResponse({
          id: req.id,
          ok: false,
          error: err instanceof Error ? err.message : String(err),
        });
      }
      return;
    }

    sendResponse({
      id: req.id,
      ok: false,
      error: `Unknown action: ${(req as { action?: string }).action}`,
    });
  });
}
