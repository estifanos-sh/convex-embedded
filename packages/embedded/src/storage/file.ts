import { Hex } from "../lib/digest";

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
