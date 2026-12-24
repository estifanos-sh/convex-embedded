/** What the chunk parity harness shares. */
import { Author } from "../../src/sequence/chunk/author";

/** The deployment's author: the seeding writer, index 0 of every dictionary. */
export const DEPLOYMENT = Author.deployment(0);

export const fnv = (hash: number, bytes: Uint8Array): number => {
  let out = hash;
  for (const byte of bytes) out = Math.imul(out ^ byte, 0x01000193) >>> 0;
  return out;
};

export const hex = (hash: number): string => hash.toString(16).padStart(8, "0");
