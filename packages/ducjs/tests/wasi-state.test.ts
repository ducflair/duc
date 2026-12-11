import { expect, test } from 'bun:test';
import { existsSync } from 'node:fs';
import { Database } from 'bun:sqlite';
import { gunzipSync } from 'fflate';
import { serializeStateToDucBytes } from '../src/wasi';
import { parseDuc } from '../src/parse';
import type { ExportedDataState } from '../src/types';

const wasiTest = existsSync(new URL('../dist/ducjs_wasi.wasm', import.meta.url)) ? test : test.skip;

wasiTest('WASI serializes current-schema models and revision sidecars under Bun', async () => {
  const state = { id: 'sandbox-model', version: '4.0.0', elements: [{ id: 'model', type: 'model', modelType: 'python', code: 'emit_output(1)', fileIds: ['source'], x: 0, y: 0, width: 100, height: 50 }],
    files: { source: { id: 'source', version: 1, updated: 1, activeRevisionId: 'revision', revisions: { revision: { id: 'revision', sizeBytes: 3, mimeType: 'model/step', created: 1 } } } }, filesData: { revision: new Uint8Array([1, 2, 3]) },
  } as unknown as ExportedDataState;
  const bytes = await serializeStateToDucBytes(state);
  const parsed = await parseDuc(new Blob([bytes]));
  expect(parsed.id).toBe('sandbox-model');
  expect(parsed.elements[0].type).toBe('model');
  expect(parsed.files?.source.activeRevisionId).toBe('revision');
  expect(parsed.files?.source.revisions.revision.sizeBytes).toBe(3);
  const sqlite = Database.deserialize(bytes[0] === 0x1f && bytes[1] === 0x8b ? gunzipSync(bytes) : bytes, true);
  try {
    const chunks = sqlite.query('SELECT data FROM external_file_revision_chunks WHERE revision_id = ?1 ORDER BY chunk_index').all('revision') as { data: Uint8Array }[];
    expect(chunks.flatMap(chunk => Array.from(chunk.data))).toEqual([1, 2, 3]);
  } finally { sqlite.close(); }
}, 30_000);

wasiTest('WASI builds an uncompressed database and appends revision bodies one at a time', async () => {
  const { appendExternalFilesToDucDatabase, writeDucDatabase } = await import('../src/wasi');
  const { mkdtempSync, rmSync, writeFileSync } = await import('node:fs');
  const { join } = await import('node:path');
  const { gzipSync } = await import('fflate');
  const { readFileSync } = await import('node:fs');
  const state = { id: 'streamed-export', version: '4.0.0', elements: [{ id: 'image', type: 'image', fileId: 'photo', x: 0, y: 0, width: 10, height: 10 }],
    files: {
      photo: { id: 'photo', version: 1, updated: 1, activeRevisionId: 'known', revisions: { known: { id: 'known', sizeBytes: 3, mimeType: 'image/png', created: 1 } } },
      scan: { id: 'scan', version: 1, updated: 1, activeRevisionId: 'unsized', revisions: { unsized: { id: 'unsized', sizeBytes: 0, mimeType: 'application/pdf', created: 1 } } },
    },
  } as unknown as ExportedDataState;
  // Sidecars under /tmp must not resolve inside the serializer's own /tmp mount.
  const workDir = mkdtempSync('/tmp/ducjs-wasi-append-test-');
  try {
    const database = join(workDir, 'drawing.sqlite');
    await writeDucDatabase(state, database);
    for (const [revisionId, fileId, bytes] of [['known', 'photo', [1, 2, 3]], ['unsized', 'scan', [4, 5, 6, 7, 8]]] as const) {
      const sidecar = join(workDir, `${revisionId}.bin`);
      writeFileSync(sidecar, new Uint8Array(bytes));
      await appendExternalFilesToDucDatabase(database, [{ fileId, revisionId, sourcePath: sidecar, mimeType: 'application/octet-stream', sizeBytes: revisionId === 'known' ? 3 : 0 }]);
      rmSync(sidecar);
    }

    const sqliteBytes = new Uint8Array(readFileSync(database));
    const parsed = await parseDuc(new Blob([gzipSync(sqliteBytes)]));
    expect(parsed.id).toBe('streamed-export');
    expect(parsed.files?.photo.revisions.known.sizeBytes).toBe(3);
    expect(parsed.files?.scan.revisions.unsized.sizeBytes).toBe(5);
    const sqlite = Database.deserialize(sqliteBytes, true);
    try {
      const read = (revision: string) => (sqlite.query('SELECT data FROM external_file_revision_chunks WHERE revision_id = ?1 ORDER BY chunk_index').all(revision) as { data: Uint8Array }[])
        .flatMap(chunk => Array.from(chunk.data));
      expect(read('known')).toEqual([1, 2, 3]);
      expect(read('unsized')).toEqual([4, 5, 6, 7, 8]);
    } finally { sqlite.close(); }

    const truncated = join(workDir, 'truncated.bin');
    writeFileSync(truncated, new Uint8Array([9]));
    await expect(appendExternalFilesToDucDatabase(database, [{ fileId: 'photo', revisionId: 'known', sourcePath: truncated, mimeType: 'image/png', sizeBytes: 3 }])).rejects.toThrow();
  } finally {
    rmSync(workDir, { recursive: true, force: true });
  }
}, 60_000);
