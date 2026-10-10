import { sha256Digest } from "../lib/sha";

export const sha256 = async (bytes: Uint8Array<ArrayBuffer>): Promise<Uint8Array> =>
  new Uint8Array(await globalThis.crypto.subtle.digest("SHA-256", bytes));

export const sha256Sync = (bytes: Uint8Array): Uint8Array => sha256Digest(bytes);
