import { base64 } from "../lib/base64";
import type { FileMetadata, FileSurface } from "./types";

/**
 * The stored digest as Convex's `_storage` documents carry it, base64 rather than hex
 * (convex-backend `crates/model/src/file_storage/virtual_table.rs`, `as_base64` from npm 1.9.0).
 */
export function sha256Base64(hex: string): string {
  return base64(Uint8Array.from(hex.match(/../g) ?? [], (pair) => Number.parseInt(pair, 16)));
}

/**
 * A stored file as `ctx.storage.getMetadata` reads it: the four fields Convex's `FileMetadata`
 * declares, its digest hex as the stored one is (convex-backend `storage_get_metadata`).
 */
export function fileMetadata(metadata: FileMetadata): {
  storageId: string;
  sha256: string;
  size: number;
  contentType?: string;
} {
  const { storageId, sha256, size, contentType } = metadata;
  return {
    storageId,
    sha256,
    size,
    ...(contentType === undefined ? {} : { contentType }),
  };
}

/**
 * The bytes the hex digest `sha256` names as a Blob built of one Blob a chunk, each read as its
 * own store call, so no call and no buffer holds more than a chunk; a Blob built of Blobs shares
 * their bytes rather than copying them. `undefined` when the store holds none, or lets go of
 * them between two reads because the file was deleted.
 */
export async function fileBlob(
  file: Pick<FileSurface, "body" | "chunk">,
  sha256: string,
  contentType: string | undefined,
): Promise<Blob | undefined> {
  const body = await file.body(sha256);
  if (body === undefined) return undefined;
  const parts: Blob[] = [];
  for (let at = 0, index = 0; at < body.size; at += body.chunk, index += 1) {
    const piece = await file.chunk(body.content, index);
    if (piece === undefined) return undefined;
    parts.push(new Blob([owned(piece)]));
  }
  return new Blob(parts, { type: contentType });
}

export function localStorageId(): string {
  return `_storage|${hex(globalThis.crypto.getRandomValues(new Uint8Array(16)))}`;
}

/** `bytes` as a view a `Blob` takes, copied only when it lies in shared memory. */
export function owned(bytes: Uint8Array): Uint8Array<ArrayBuffer> {
  const { buffer } = bytes;
  return buffer instanceof ArrayBuffer
    ? new Uint8Array(buffer, bytes.byteOffset, bytes.byteLength)
    : new Uint8Array(bytes);
}

function hex(bytes: Uint8Array): string {
  return Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
}
