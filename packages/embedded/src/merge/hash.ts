import { sha256Digest } from "../lib/sha";

/** Hashes only the view's bytes; its backing buffer may hold adjacent data. */
export const sha256 = async (bytes: Uint8Array): Promise<Uint8Array> =>
  new Uint8Array(await globalThis.crypto.subtle.digest("SHA-256", bytes.slice().buffer));

export const sha256Sync = (bytes: Uint8Array): Uint8Array => sha256Digest(bytes);
