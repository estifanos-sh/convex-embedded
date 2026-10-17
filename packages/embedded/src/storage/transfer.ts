import { EmbeddedError } from "../lib/error";
import { owned } from "./file";
import type { FileSurface } from "./types";

/** What a download reads: the URL, the stage its body goes to, and the stage's chunk size. */
export interface Incoming {
  url: string;
  stage: number;
  chunk: number;
}

/** What an upload sends: the store's content, its size, and where it goes. */
export interface Outgoing {
  content: number;
  size: number;
  contentType?: string;
  uploadUrl: string;
}

/**
 * Moves a file's bytes between the store and the deployment one chunk at a time, so no buffer
 * holds the file: an upload reads the store's content a chunk a call, and a download appends the
 * response's pieces to a stage as they arrive. Each host gives the one its platform can stream
 * (`fetch` in the browser, `node:http` on Node and Bun, the Expo module on mobile).
 */
export interface Transfer {
  upload(
    file: Pick<FileSurface, "chunk">,
    upload: Outgoing,
    signal: AbortSignal,
  ): Promise<{ status: number; body: string }>;
  download(
    file: Pick<FileSurface, "append">,
    download: Incoming,
    signal: AbortSignal,
  ): Promise<number>;
}

/**
 * The chunks of `content` up to `size`, each read as its own store call when the one before it is
 * taken. A content the store lets go of before its end (the file was deleted) ends the upload, and
 * so does `signal`, checked around every read, so a transfer the socket's close aborted stops
 * reading and holding the file at once.
 */
export async function* chunks(
  file: Pick<FileSurface, "chunk">,
  content: number,
  size: number,
  signal: AbortSignal,
): AsyncGenerator<Uint8Array<ArrayBuffer>> {
  for (let at = 0, index = 0; at < size; index += 1) {
    signal.throwIfAborted();
    const piece = await file.chunk(content, index);
    signal.throwIfAborted();
    if (piece === undefined || piece.length === 0)
      throw new EmbeddedError("EMBEDDED_REPLICATION", "the uploaded file left the store");
    at += piece.length;
    yield owned(piece);
  }
}

/**
 * The bytes `upload` names as one Blob of chunk Blobs, each chunk read as its own store call: a
 * Blob gives a request a known length on every engine, and a Blob built of Blobs shares their
 * bytes.
 */
export async function gather(
  file: Pick<FileSurface, "chunk">,
  upload: Outgoing,
  signal: AbortSignal,
): Promise<Blob> {
  const parts: Blob[] = [];
  for await (const piece of chunks(file, upload.content, upload.size, signal))
    parts.push(new Blob([piece]));
  return new Blob(
    parts,
    upload.contentType === undefined ? undefined : { type: upload.contentType },
  );
}

/**
 * Appends the body of `response` to `stage` in appends of exactly `chunk` bytes but the last, so
 * no append holds more than a chunk in the store's memory however the platform's reader cuts the
 * body: a long piece is cut, and short ones gather in one chunk-sized buffer. Answers the status;
 * a failed response appends nothing.
 */
export async function appendBody(
  file: Pick<FileSurface, "append">,
  { stage, chunk }: Incoming,
  response: Response,
): Promise<number> {
  if (!response.ok || response.body === null) {
    await response.body?.cancel();
    return response.status;
  }
  const reader = response.body.getReader();
  const gathered = new Uint8Array(chunk);
  let held = 0;
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      for (let at = 0; at < value.length;) {
        if (held === 0 && value.length - at >= chunk) {
          await file.append(stage, value.subarray(at, at + chunk));
          at += chunk;
          continue;
        }
        const taken = Math.min(chunk - held, value.length - at);
        gathered.set(value.subarray(at, at + taken), held);
        held += taken;
        at += taken;
        if (held === chunk) {
          await file.append(stage, gathered);
          held = 0;
        }
      }
    }
    if (held > 0) await file.append(stage, gathered.subarray(0, held));
    return response.status;
  } finally {
    reader.releaseLock();
  }
}
