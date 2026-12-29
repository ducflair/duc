import { afterAll, afterEach, expect, spyOn, test } from "bun:test";
import { loadStudioEnvironment } from "../src/thumbnails/studioEnvironment";
import { MAX_STUDIO_ENVIRONMENT_BYTES, findStudioEnvironmentProblem, readStudioEnvironmentFile } from "../src/utils/studioEnvironment";
import { hdr } from "./helpers/hdr";

const request = spyOn(globalThis, "fetch");
const complaint = spyOn(console, "error").mockImplementation(() => {});
afterEach(() => { request.mockReset(); complaint.mockClear(); });
afterAll(() => { request.mockRestore(); complaint.mockRestore(); });

const answer = (create: () => Response) => request.mockImplementation((async () => create()) as unknown as typeof fetch);
const load = (studio: object, readFile?: Parameters<typeof loadStudioEnvironment>[2]) => loadStudioEnvironment({ studio: { active: true, ...studio } }, null, readFile);

test("fetches the presets the 3D viewer would show, without following redirects", async () => {
  answer(() => new Response(hdr(8, 4)));
  expect(await load({ environment: "canary_wharf" })).toEqual(hdr(8, 4));
  await load({ environment: "canary_wharf", highResEnvironment: true });
  expect(request.mock.calls.map(([url]) => url)).toEqual([
    "https://dl.polyhaven.org/file/ph-assets/HDRIs/hdr/2k/canary_wharf_2k.hdr",
    "https://dl.polyhaven.org/file/ph-assets/HDRIs/hdr/4k/canary_wharf_4k.hdr",
  ]);
  for (const [, options] of request.mock.calls) expect(options?.redirect).toBe("error");
});

test("never downloads an address chosen by the drawing", async () => {
  for (const environment of ["studio", "none", "unknown", "https://example.com/room.hdr", "http://127.0.0.1/admin", "file:///etc/passwd", "studio_environment_../x"]) {
    expect(await load({ environment })).toBeUndefined();
    expect(await loadStudioEnvironment(undefined, { studio: { active: true, environment } } as any)).toBeUndefined();
  }
  expect(await load({ active: false, environment: "canary_wharf" })).toBeUndefined();
  expect(request).not.toHaveBeenCalled();
});

test("reads uploaded environments from the drawing", async () => {
  const id = "studio_environment_sunset";
  const files = { [id]: { id, activeRevisionId: "r2", revisions: {} } } as any;
  const read = (environment: string) => readStudioEnvironmentFile(environment, files, { r1: hdr(1, 1), r2: hdr(8, 4) });
  expect(await load({ environment: id }, read)).toEqual(hdr(8, 4));
  expect(await load({ environment: "studio_environment_other" }, read)).toBeUndefined();
  expect(await load({ environment: id })).toBeUndefined();
  expect(await load({ environment: id }, () => hdr(100000, 50000))).toBeUndefined();
  expect(request).not.toHaveBeenCalled();
});

test("goes on without a panorama that cannot be reached or is not one", async () => {
  answer(() => new Response("", { status: 404 }));
  expect(await load({ environment: "canary_wharf" })).toBeUndefined();
  request.mockImplementation((async () => { throw new Error("offline"); }) as unknown as typeof fetch);
  expect(await load({ environment: "canary_wharf" })).toBeUndefined();
  answer(() => new Response("<html>"));
  expect(await load({ environment: "canary_wharf" })).toBeUndefined();
  expect(complaint).toHaveBeenCalledTimes(3);
});

test("stops a download that never ends", async () => {
  let sent = 0;
  answer(() => new Response(new ReadableStream({ pull(controller) { sent += 1 << 20; controller.enqueue(new Uint8Array(1 << 20)); } })));
  expect(await load({ environment: "canary_wharf" })).toBeUndefined();
  expect(sent).toBeLessThan(MAX_STUDIO_ENVIRONMENT_BYTES + (8 << 20));
});

test("judges HDR files by their header", () => {
  expect(findStudioEnvironmentProblem(hdr(4096, 2048))).toBeNull();
  expect(findStudioEnvironmentProblem(hdr(8, 4, { header: "# Made by hand\nEXPOSURE=1.0\nFORMAT=32-bit_rle_rgbe\n" }))).toBeNull();
  expect(findStudioEnvironmentProblem(hdr(8192, 4096))).toBe("dimensions");
  expect(findStudioEnvironmentProblem(new Uint8Array(MAX_STUDIO_ENVIRONMENT_BYTES + 1))).toBe("size");
  // three.js would take the size from inside the header, where other decoders do not look.
  expect(findStudioEnvironmentProblem(hdr(8, 4, { header: "FORMAT=32-bit_rle_rgbe\n-Y 60000 +X 60000\n" }))).toBe("format");
  for (const bytes of [new Uint8Array(), new TextEncoder().encode("#?RADIANCE\n"), hdr(8, 4, { header: "" }), hdr(8, 4, { size: "+X 8 -Y 4\n" }), hdr(0, 0)]) {
    expect(findStudioEnvironmentProblem(bytes)).toBe("format");
  }
});
