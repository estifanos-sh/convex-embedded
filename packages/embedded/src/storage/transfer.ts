import { EmbeddedError } from "../lib/error";
import { owned } from "./file";
import type { TransferSurface } from "./types";
import type { Answer } from "../../../../docs/spec/files/upload.yaml";

/** What a download reads: its operation, the URL, and the store's chunk unit. */
export interface Incoming {
  op: number;
  url: string;
  chunk: number;
}

/** What an upload sends: its operation, its size, and where it goes. */
export interface Outgoing {
  op: number;
  size: number;
  contentType?: string;
  uploadUrl: string;
}

/**
 * Moves a file's bytes between the store and the deployment one chunk at a time, so no buffer
 * holds the file: an upload reads its POST's bytes a chunk a call, and a download appends the
 * response's pieces to its stage as they arrive, each by the operation the core issued. Each host
 * gives the one its platform can stream (`fetch` in the browser, `node:http` on Node and Bun, the
 * Expo module on mobile). The core's cancel ends a download (`signal`) but never an upload, whose
 * answer the core keeps across its client's end ({@link Answer}).
 */
export interface Transfer {
  upload(store: TransferSurface, upload: Outgoing): Promise<{ status: number; body: string }>;
  download(store: TransferSurface, download: Incoming, signal: AbortSignal): Promise<number>;
}

/**
 * The chunks the POST `op` sends up to `size`, each read as its own store call when the one before
 * it is taken. A POST the core no longer holds, or a content the store let go of before its end
 * (the file was deleted), ends the upload.
 */
export async function* chunks(
  store: TransferSurface,
  op: number,
  size: number,
): AsyncGenerator<Uint8Array<ArrayBuffer>> {
  for (let at = 0, index = 0; at < size; index += 1) {
    const piece = await store.chunk(op, index);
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
export async function gather(store: TransferSurface, upload: Outgoing): Promise<Blob> {
  const parts: Blob[] = [];
  for await (const piece of chunks(store, upload.op, upload.size)) parts.push(new Blob([piece]));
  return new Blob(
    parts,
    upload.contentType === undefined ? undefined : { type: upload.contentType },
  );
}

/**
 * Appends the body of `response` to the stage the read `op` fills, each piece as the platform's
 * reader gives it: the core cuts the stage's chunks. Answers the status; a failed response appends
 * nothing.
 */
export async function appendBody(
  store: TransferSurface,
  { op }: Incoming,
  response: Response,
): Promise<number> {
  if (!response.ok || response.body === null) {
    await response.body?.cancel();
    return response.status;
  }
  const reader = response.body.getReader();
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      await store.append(op, value);
    }
    return response.status;
  } finally {
    reader.releaseLock();
  }
}
