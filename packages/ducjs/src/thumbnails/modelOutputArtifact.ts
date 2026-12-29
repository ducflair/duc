import { isStudioEnvironmentFileId } from '../utils/studioEnvironment';
import crypto from 'node:crypto';
import type { DucExternalFiles, ExternalFilesData, DucModelElement, ExternalFileId } from '../types';

export interface ModelOutputArtifact {
  envelope: { version: 1; kind: string; renderer: string; mimeType: string; contentHash: string; sourceFingerprint: string; inputFingerprints: Record<string, string> };
  data: Uint8Array;
  preview?: Uint8Array;
}

const hash = (data: string | Uint8Array) => crypto.createHash('sha256').update(data).digest('hex');
const revisionBytes = (fileId: string, files?: DucExternalFiles, data?: ExternalFilesData) => {
  const revisionId = files?.[fileId as ExternalFileId]?.activeRevisionId;
  return revisionId ? data?.[revisionId] : undefined;
};

export const readPersistedModelArtifact = (element: DucModelElement, files?: DucExternalFiles, data?: ExternalFilesData): ModelOutputArtifact | null => {
  const output = (element.customData as any)?.modelOutput;
  if (output?.version !== 1 || output.status !== 'fresh' || typeof output.fileId !== 'string') return null;
  if (output.sourceFingerprint !== hash(JSON.stringify({ code: element.code || '', modules: [] }))) return null;
  const inputs = (element.fileIds || []).filter(id => !isStudioEnvironmentFileId(id) && !id.startsWith('model_output_') && !id.startsWith('model_preview_') && !id.startsWith('dwg_dxf_cache_') && !(element.modelType?.toLowerCase() === 'python' && id.startsWith('model_python_')));
  const fingerprints = Object.keys(output.inputFingerprints || {});
  if (inputs.length !== fingerprints.length || inputs.some(id => !fingerprints.includes(id))) return null;
  for (const [id, expected] of Object.entries(output.inputFingerprints || {})) {
    const bytes = revisionBytes(id, files, data);
    const file = files?.[id as ExternalFileId];
    const checksum = file?.revisions[file.activeRevisionId]?.checksum;
    if (bytes ? hash(bytes) !== expected : checksum !== expected) return null;
  }
  const bytes = revisionBytes(output.fileId, files, data);
  if (!bytes?.byteLength || hash(bytes) !== output.contentHash) return null;
  return { envelope: output, data: bytes, preview: output.previewFileId ? revisionBytes(output.previewFileId, files, data) : undefined };
};

export const parseModelArtifactPayload = (payload: string): ModelOutputArtifact => {
  const value = JSON.parse(payload);
  const data = value.dataBase64 ? new Uint8Array(Buffer.from(value.dataBase64, 'base64')) : new TextEncoder().encode(value.content || '');
  if (value.type !== 'artifact' || value.envelope?.version !== 1 || hash(data) !== value.envelope.contentHash) throw new Error('Invalid model output artifact');
  return { envelope: value.envelope, data };
};
