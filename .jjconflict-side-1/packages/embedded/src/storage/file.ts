import { base64 } from "../lib/base64";
import type { FileMetadata } from "./types";

/** The stored digest as Convex's `_storage` rows carry it: the same bytes, base64 rather than hex. */
export function sha256Base64(hex: string): string {
  return base64(Uint8Array.from(hex.match(/../g) ?? [], (pair) => Number.parseInt(pair, 16)));
}

/** A stored file as a function reads it: the four fields Convex's `FileMetadata` declares. */
export function fileMetadata(metadata: FileMetadata): {
  storageId: string;
  sha256: string;
  size: number;
  contentType?: string;
} {
  const { storageId, size, contentType } = metadata;
  return {
    storageId,
    sha256: sha256Base64(metadata.sha256),
    size,
    ...(contentType === undefined ? {} : { contentType }),
  };
}

export function localStorageId(): string {
  return `_storage|${hex(globalThis.crypto.getRandomValues(new Uint8Array(16)))}`;
}

export async function sha256Hex(bytes: Uint8Array): Promise<string> {
  const digest = await globalThis.crypto.subtle.digest("SHA-256", copyArrayBuffer(bytes));
  return hex(new Uint8Array(digest));
}

export function copyArrayBuffer(bytes: Uint8Array): ArrayBuffer {
  return bytes.slice().buffer;
}

function hex(bytes: Uint8Array): string {
  return Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
}
