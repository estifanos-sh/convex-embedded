import { Minted } from "../lib/minted";
import type { Chunked } from "../../../../docs/spec/runtime/port.yaml";

export function localStorageId(): string {
  return Minted.text("_storage", globalThis.crypto.getRandomValues(new Uint8Array(16)));
}

/** {@link Chunked} */
export function owned(bytes: Uint8Array): Uint8Array<ArrayBuffer> {
  const { buffer } = bytes;
  return buffer instanceof ArrayBuffer
    ? new Uint8Array(buffer, bytes.byteOffset, bytes.byteLength)
    : new Uint8Array(bytes);
}
