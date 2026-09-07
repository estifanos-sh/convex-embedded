/**
 * The kernel's one SHA-256.
 *
 * Every canonical identity here is a domain-separated digest, so this runs under all of them. It is
 * one function rather than one per module so that a future change — a different digest, a synchronous
 * implementation, a hardware path — cannot land in four places and miss the fifth.
 */

/**
 * The copy is required, not defensive. `subtle.digest` takes a `BufferSource`, and a `Uint8Array`
 * that is a view onto a larger buffer would otherwise hash the whole buffer rather than the view.
 */
export const sha256 = async (bytes: Uint8Array): Promise<Uint8Array> => {
  const subtle = (globalThis.crypto as Crypto | undefined)?.subtle;
  if (subtle === undefined) {
    throw new Error("the CRDT kernel requires crypto.subtle.digest for SHA-256");
  }
  const copy = bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
  return new Uint8Array(await subtle.digest("SHA-256", copy as ArrayBuffer));
};
