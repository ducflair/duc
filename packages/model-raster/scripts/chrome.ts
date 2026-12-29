/** Runs code of the 3D viewer in an installed Chrome. Only the scripts in this folder need it. */
import { existsSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";

const findChrome = () => {
  const candidates = [
    process.env.CHROME_PATH,
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe",
    ...["google-chrome", "chromium", "chromium-browser"].map((name) => Bun.which(name)),
  ];
  const found = candidates.find((candidate) => candidate && existsSync(candidate));
  if (!found) throw new Error("Chrome is needed for this script. Install it or set CHROME_PATH.");
  return found;
};

/** Bundles `entry` as a page. The page calls `GET /input` for `input` and answers with `POST /result`. */
export const runInChrome = async (entry: string, input: unknown = null): Promise<Uint8Array> => {
  const built = await Bun.build({ entrypoints: [entry], target: "browser" });
  if (!built.success) throw new AggregateError(built.logs, `Cannot bundle ${entry}`);
  const script = await built.outputs[0].text();
  const { promise, resolve, reject } = Promise.withResolvers<Uint8Array>();
  const server = Bun.serve({
    hostname: "127.0.0.1",
    port: 0,
    maxRequestBodySize: 1 << 30,
    async fetch(request) {
      const { pathname } = new URL(request.url);
      if (pathname === "/page.js") return new Response(script, { headers: { "content-type": "text/javascript" } });
      if (pathname === "/input") return Response.json(input);
      if (pathname === "/result") resolve(new Uint8Array(await request.arrayBuffer()));
      if (pathname === "/error") reject(new Error(await request.text()));
      if (pathname !== "/") return new Response();
      return new Response('<!doctype html><meta charset="utf-8"><body><script type="module" src="/page.js"></script>', { headers: { "content-type": "text/html" } });
    },
  });
  const profile = mkdtempSync(path.join(tmpdir(), "model-raster-chrome-"));
  const chrome = Bun.spawn([findChrome(), "--headless=new", "--no-first-run", "--disable-extensions", "--remote-debugging-port=0", `--user-data-dir=${profile}`, server.url.href], { stdout: "ignore", stderr: "ignore" });
  const timeout = setTimeout(() => reject(new Error("The page did not finish in time")), 120_000);
  try {
    return await promise;
  } finally {
    clearTimeout(timeout);
    chrome.kill();
    await chrome.exited;
    await server.stop(true);
    rmSync(profile, { recursive: true, force: true, maxRetries: 5 });
  }
};
