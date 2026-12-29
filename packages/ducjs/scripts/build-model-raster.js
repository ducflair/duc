import { spawnSync } from 'child_process';
import fs from 'fs';
import path from 'path';
import { fileURLToPath } from 'url';

const cratePath = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../model-raster');
const target = 'wasm32-unknown-unknown';
const profile = 'model-raster';

/** Compiles the 3D model renderer to a WebAssembly file without JavaScript bindings. */
export function buildModelRaster(distDir) {
  console.log('Building the model renderer...');
  // Runs in the crate's folder, whose Cargo configuration turns on SIMD.
  const args = ['rustc', '--lib', '--crate-type', 'cdylib', '--profile', profile, '--target', target, '--features', 'ffi', '--message-format', 'json-render-diagnostics'];
  const cargo = spawnSync('cargo', args, { cwd: cratePath, encoding: 'utf8', maxBuffer: 1 << 28, stdio: ['ignore', 'pipe', 'inherit'] });
  if (cargo.status !== 0) throw new Error(`Building the model renderer failed with exit code ${cargo.status}`);
  const file = cargo.stdout.split('\n').filter(Boolean).map((line) => JSON.parse(line))
    .flatMap((message) => (message.reason === 'compiler-artifact' && message.target.name === 'model_raster' ? message.filenames : []))
    .find((name) => name.endsWith('.wasm'));
  if (!file) throw new Error('Cargo reported no WebAssembly file for the model renderer');
  fs.copyFileSync(file, path.join(distDir, 'model_raster.wasm'));
}
