import type { GenericDocument } from "convex/server";
import type { JSONValue } from "convex/values";

import type { Read } from "./reads";
import type { Projected } from "../../../../docs/spec/sync/peers.yaml";

/**
 * {@link Projected}: a paginated read as a lease names it: its range, the index it reads and each
 * filter as convex-js serializes it, and whether it stayed untouched, the handler making no `get`
 * and no `ownKeys` on the page it was handed before its answer was sealed. Every row of the page
 * is reached through that array, so a handler that reads one touches it.
 */
export class Stream {
  #touched = false;
  #sealed = false;

  constructor(
    readonly read: Read,
    readonly index: string,
    readonly filters: readonly JSONValue[],
  ) {}

  get untouched(): boolean {
    return !this.#touched;
  }

  /** The page as its handler is handed it. */
  watch(rows: GenericDocument[]): GenericDocument[] {
    return new Proxy(rows, {
      get: (target, key, receiver): unknown => {
        this.#touch();
        return Reflect.get(target, key, receiver);
      },
      ownKeys: (target) => {
        this.#touch();
        return Reflect.ownKeys(target);
      },
    });
  }

  /** The answer is sealed: what reads the page from now on is its encoding, not the handler. */
  seal(): void {
    this.#sealed = true;
  }

  #touch(): void {
    if (!this.#sealed) this.#touched = true;
  }
}
