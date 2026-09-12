import { sha256Bytes } from "../lib/sha";

/**
 * Slice only the view's bytes; passing its backing buffer would also hash adjacent data.
 */
export const sha256 = async (bytes: Uint8Array): Promise<Uint8Array> => {
  const subtle = (globalThis.crypto as Crypto | undefined)?.subtle;
  if (subtle === undefined) {
    throw new Error("the merge engine requires crypto.subtle.digest for SHA-256");
  }
  const copy = bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
  return new Uint8Array(await subtle.digest("SHA-256", copy as ArrayBuffer));
};

export const sha256Sync = (bytes: Uint8Array): Uint8Array => {
  const digest = sha256Bytes(bytes);
  return Uint8Array.from({ length: 32 }, (_, at) =>
    Number.parseInt(digest.slice(at * 2, at * 2 + 2), 16),
  );
};
