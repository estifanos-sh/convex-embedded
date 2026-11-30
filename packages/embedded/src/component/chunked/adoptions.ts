/**
 * The window's adoption log (`chunkAdoptions`): the first view that adopts an outside write logs
 * its adoption in the transaction that commits its row, and every later reader of the window and
 * the fold reuse it ({@link Adopted}). Only a view whose row commits writes it, and only while an
 * outside write is unfolded; the fold that consumes the window deletes it.
 */
import type { Value } from "convex/values";

import type { Store } from "./store";
import type { Adopted } from "../../../../../docs/spec/fields/log.yaml";

/** An adoption a view derived past the log it read, as its row's transaction logs it. */
export interface Logging {
  readonly index: number;
  readonly writer: string;
  readonly digest: string;
  readonly value: Value;
}

export class Adoptions {
  constructor(private readonly store: Store) {}

  /** `adoption`, which a view standing on control counter `counter` and the log's first `logged`
   * adoptions derived, logged where the window still holds that log and nothing at its index;
   * whether the view's keys are the window's: false where another view logged another adoption at
   * that index, or a fold since gave its index another writer, the view then read again in the
   * transaction. A fold that adopted the same value since leaves nothing to log. */
  async log(
    { field, rowId }: { readonly field: string; readonly rowId: string },
    counter: number,
    logged: number,
    adoption: Logging,
  ): Promise<boolean> {
    const named = await this.store.named(field, adoption.index);
    if (named !== null) return named.writer === adoption.writer;
    const docs = await this.store.adoptions(field);
    if (docs.some((doc) => doc.counter !== counter)) return false;
    const held = docs.find((doc) => doc.index === adoption.index);
    if (held !== undefined)
      return held.digest === adoption.digest && held.writer === adoption.writer;
    if (docs.length !== logged) return false;
    if (logged === 0 && (await this.store.head(field))?.version.counter !== counter) return false;
    await this.store.insert("chunkAdoptions", { field, rowId, counter, ...adoption });
    return true;
  }
}
