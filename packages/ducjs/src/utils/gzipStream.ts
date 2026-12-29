import { AsyncGzip } from "fflate";

/** Pull-based gzip for runtimes without `CompressionStream`. */
const compressWithFflate = (source: ReadableStream<Uint8Array<ArrayBuffer>>): ReadableStream<Uint8Array> => {
  const reader = source.getReader();
  const output: Uint8Array[] = [];
  let failure: Error | null = null;
  let finished = false;
  let wake = (): void => undefined;
  const gzip = new AsyncGzip((error, chunk, final) => {
    failure = error;
    if (chunk?.byteLength) output.push(chunk);
    finished ||= final;
    wake();
  });
  gzip.ondrain = () => wake();

  return new ReadableStream<Uint8Array>({
    async pull(controller) {
      while (!output.length && !failure && !finished) {
        const next = await reader.read();
        const answered = new Promise<void>((resolve) => { wake = resolve; });
        gzip.push(next.done ? new Uint8Array() : next.value, next.done);
        await answered;
        while (next.done && !finished && !failure) await new Promise<void>((resolve) => { wake = resolve; });
      }
      if (failure) throw failure;
      for (const chunk of output.splice(0)) controller.enqueue(chunk);
      if (finished) controller.close();
    },
    async cancel(reason) {
      gzip.terminate();
      await reader.cancel(reason);
    },
  }, { highWaterMark: 0 });
};

/** Gzips `source` without reading ahead of the consumer. */
export const compressGzip = (source: ReadableStream<Uint8Array<ArrayBuffer>>): ReadableStream<Uint8Array> => (
  typeof CompressionStream === "undefined" ? compressWithFflate(source) : source.pipeThrough(new CompressionStream("gzip"))
);
