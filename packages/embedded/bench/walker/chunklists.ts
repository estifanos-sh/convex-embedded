/** What the list-shaped searches of the parity harness share. */
import type { Value } from "convex/values";

import { EmbeddedInvariantError } from "../../src/lib/error";
import { Writer as Bytes } from "../../src/lib/writer";
import type { Writer } from "../../src/sequence/writer";
import type { Chunk } from "../../src/sequence/chunk/codec";
import type { Chunks } from "../../src/sequence/chunk/fold";
import type { Ids } from "../../src/sequence/chunk/ids";
import type { Inc } from "../../src/sequence/chunk/key";
import { Author } from "../../src/sequence/chunk/author";
import { writer } from "./chunk";

export class Store implements Chunks {
  readonly chunks = new Map<Inc, Chunk>();
  readonly shelves = new Map<Inc, Ids>();

  read(inc: Inc): Chunk {
    const chunk = this.chunks.get(inc);
    if (chunk === undefined) throw new EmbeddedInvariantError(`chunk ${inc}`);
    return chunk.clone();
  }

  ids(number: Inc): Ids {
    const ids = this.shelves.get(number);
    if (ids === undefined) throw new EmbeddedInvariantError(`index chunk ${number}`);
    return ids.clone();
  }
}

/** The deployment's author: the seeding writer, index 0 of every dictionary. */
export const DEPLOYMENT = Author.deployment(0);
export const seeder = (): Writer => writer(0);

export const fnv = (hash: number, bytes: Uint8Array): number => {
  let out = hash;
  for (const byte of bytes) out = Math.imul(out ^ byte, 0x01000193) >>> 0;
  return out;
};

const spelled = (value: Value): Uint8Array => {
  const out = new Bytes();
  out.value(value);
  return out.finish();
};

export const sameBytes = (a: Uint8Array, b: Uint8Array): boolean =>
  a.length === b.length && a.every((byte, index) => byte === b[index]);

export const same = (a: Value, b: Value): boolean => sameBytes(spelled(a), spelled(b));

export const NONE = Number.MAX_SAFE_INTEGER;

export const hex = (hash: number): string => hash.toString(16).padStart(8, "0");
