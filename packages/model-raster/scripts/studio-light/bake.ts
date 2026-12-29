/**
 * Regenerates `src/studio/light.bin` from three-cad-viewer's own "studio" environment. Run it with
 * `bun scripts/studio-light/bake.ts` when an upgrade of three-cad-viewer changes that environment.
 */
import path from "node:path";
import { runInChrome } from "../chrome";
import { LEVELS } from "./levels";

const toHalf = (value: number) => {
  if (value < 2 ** -24) return 0;
  const exponent = Math.max(Math.floor(Math.log2(value)), -14);
  const mantissa = Math.round((value / 2 ** exponent - 1) * 1024);
  return value < 2 ** -14 ? Math.round(value * 2 ** 24) : ((exponent + 15) << 10) + mantissa;
};

const data = await runInChrome(path.join(import.meta.dir, "page.ts"));
const values = new Float32Array(data.buffer);
const output = path.resolve(import.meta.dir, "../../src/studio/light.bin");
await Bun.write(output, Uint16Array.from(values, toHalf));
const sharpest = values.subarray(0, LEVELS[0].size ** 2 * 6);
console.log(`${values.length} values from ${sharpest.reduce((a, b) => Math.min(a, b))} to ${sharpest.reduce((a, b) => Math.max(a, b))} in ${output}`);
