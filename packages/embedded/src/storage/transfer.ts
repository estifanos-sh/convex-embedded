import { EmbeddedError } from "../lib/error";
import { owned } from "./file";
import type { TransferSurface } from "./types";
import type { Answer } from "../../../../docs/spec/files/upload.yaml";
import type { Chunked } from "../../../../docs/spec/runtime/port.yaml";

/** {@link Chunked} */
export interface Inbound {
  op: number;
  url: string;
  chunk: number;
}

/** {@link Chunked} */
export interface Outbound {
  op: number;
  size: number;
  contentType?: string;
  uploadUrl: string;
}

/** {@link Chunked} {@link Answer} */
export interface Transfer {
  upload(store: TransferSurface, upload: Outbound): Promise<{ status: number; body: string }>;
  download(store: TransferSurface, download: Inbound, signal: AbortSignal): Promise<number>;
}

/** {@link Chunked} */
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

/** {@link Chunked} */
export async function gather(store: TransferSurface, upload: Outbound): Promise<Blob> {
  const parts: Blob[] = [];
  for await (const piece of chunks(store, upload.op, upload.size)) parts.push(new Blob([piece]));
  return new Blob(
    parts,
    upload.contentType === undefined ? undefined : { type: upload.contentType },
  );
}

/** {@link Chunked} */
export async function appendBody(
  store: TransferSurface,
  { op }: Inbound,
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
