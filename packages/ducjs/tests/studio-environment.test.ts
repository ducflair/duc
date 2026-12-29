import { afterEach, expect, spyOn, test } from "bun:test";
import { loadStudioEnvironment } from "../src/thumbnails/studioEnvironment";

const request = spyOn(globalThis, "fetch");
const complaint = spyOn(console, "error").mockImplementation(() => {});
afterEach(() => { request.mockReset(); complaint.mockClear(); });

const load = (studio: object) => loadStudioEnvironment({ studio: { active: true, ...studio } });

test("fetches the panorama the 3D viewer would show", async () => {
  request.mockImplementation((async () => new Response(new Uint8Array([1, 2]))) as unknown as typeof fetch);
  expect(await load({ environment: "canary_wharf" })).toEqual(new Uint8Array([1, 2]));
  await load({ environment: "canary_wharf", highResEnvironment: true });
  await load({ environment: "https://example.com/room.hdr" });
  expect(request.mock.calls.map(([url]) => url)).toEqual([
    "https://dl.polyhaven.org/file/ph-assets/HDRIs/hdr/2k/canary_wharf_2k.hdr",
    "https://dl.polyhaven.org/file/ph-assets/HDRIs/hdr/4k/canary_wharf_4k.hdr",
    "https://example.com/room.hdr",
  ]);
});

test("downloads nothing for views that need no panorama", async () => {
  for (const environment of ["studio", "none", "file:///etc/passwd", "unknown"]) expect(await load({ environment })).toBeUndefined();
  expect(await load({ active: false, environment: "canary_wharf" })).toBeUndefined();
  expect(request).not.toHaveBeenCalled();
});

test("goes on without a panorama that cannot be reached", async () => {
  request.mockImplementationOnce((async () => new Response("", { status: 404 })) as unknown as typeof fetch);
  expect(await load({ environment: "canary_wharf" })).toBeUndefined();
  request.mockImplementationOnce((async () => { throw new Error("offline"); }) as unknown as typeof fetch);
  expect(await load({ environment: "canary_wharf" })).toBeUndefined();
  expect(complaint).toHaveBeenCalledTimes(2);
});
