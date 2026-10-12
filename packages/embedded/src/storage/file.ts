import { base64 } from "../lib/base64";
import { Hex } from "../lib/digest";
import type { FileMetadata } from "./types";

/**
 * The stored digest as Convex's `_storage` documents carry it, base64 rather than hex
 * (convex-backend `crates/model/src/file_storage/virtual_table.rs`, `as_base64` from npm 1.9.0).
 */
export function sha256Base64(hex: string): string {
  return base64(Hex.decode(hex) ?? new Uint8Array(0));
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

export function localStorageId(): string {
  return `_storage|${Hex.encode(globalThis.crypto.getRandomValues(new Uint8Array(16)))}`;
}

/** `bytes` as a view a `Blob` takes, copied only when it lies in shared memory. */
export function owned(bytes: Uint8Array): Uint8Array<ArrayBuffer> {
  const { buffer } = bytes;
  return buffer instanceof ArrayBuffer
    ? new Uint8Array(buffer, bytes.byteOffset, bytes.byteLength)
    : new Uint8Array(bytes);
}
