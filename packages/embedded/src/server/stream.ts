import type { GenericDocument } from "convex/server";
import type { JSONValue } from "convex/values";

import { PLAIN } from "./clones";
import { IndexKey } from "./key";
import type { Read } from "./reads";
import type { Projected } from "../../../../docs/spec/sync/peers.yaml";

/**
 * {@link Projected}: a range read as a lease names it: its range, the index it reads (none for a
 * search, whose rows no index range bounds) and each filter as convex-js serializes it, and whether
 * it stayed untouched, the handler making no `get` and no `ownKeys` on the array it was handed
 * before its answer was sealed. Every row of the array is reached through it, so a handler that
 * reads one touches it; a read that hands no array (`take`, `first`, `unique`, an iteration) is
 * touched as it is made.
 */
export class Stream {
  #touched: boolean;
  #sealed = false;

  constructor(
    readonly read: Read,
    readonly index: string,
    readonly filters: readonly JSONValue[],
    /** The key of the range's equality prefix, which `read`'s bounds follow. */
    readonly prefix: Uint8Array,
    touched = false,
    /** The value the equality prefix holds of each field it names. */
    readonly equal: ReadonlyMap<string, unknown> = new Map(),
  ) {
    this.#touched = touched;
  }

  /** The range's lower bound as the index's whole key. */
  get lo(): Uint8Array {
    return IndexKey.join([this.prefix, new Uint8Array(this.read.lo)]);
  }

  /** The range's upper bound as the index's whole key. */
  get hi(): Uint8Array {
    return IndexKey.join([this.prefix, new Uint8Array(this.read.hi)]);
  }

  get untouched(): boolean {
    return !this.#touched;
  }

  /** The page as its handler is handed it. */
  watch(rows: GenericDocument[]): GenericDocument[] {
    return new Proxy(rows, {
      get: (target, key, receiver): unknown => {
        // A promise resolved with the array reads its `then`, which reads no row.
        if (key !== "then") this.touch();
        return key === PLAIN ? target : Reflect.get(target, key, receiver);
      },
      ownKeys: (target) => {
        this.touch();
        return Reflect.ownKeys(target);
      },
    });
  }

  /** The answer is sealed: what reads the page from now on is its encoding, not the handler. */
  seal(): void {
    this.#sealed = true;
  }

  /** The handler read the stream's rows other than through the array it hands on. */
  touch(): void {
    if (!this.#sealed) this.#touched = true;
  }
}
