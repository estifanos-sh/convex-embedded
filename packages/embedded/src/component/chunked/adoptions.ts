/**
 * The window's adoption log (`chunkAdoptions`): the first view that adopts an outside write logs
 * its adoption in the transaction that commits its row, and every later reader of the window and
 * the fold reuse it ({@link Adopted}). Only a view whose row commits writes it, and only while an
 * outside write is unfolded; the fold that consumes the window deletes it. The control counts the
 * window's adoptions (`adopted`), so a reader whose control counts none reads no log.
 */
import type { Value } from "convex/values";

import { EmbeddedInvariantError } from "../../lib/error";
import type { Store } from "./store";
import type { Adopted } from "../../../../../docs/spec/fields/log.yaml";

/** An adoption a view derived past the log it read, as its row's transaction logs it. */
export interface Adoption {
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
    adoption: Adoption,
  ): Promise<boolean> {
    const named = await this.store.named(field, adoption.index);
    if (named !== null) return named.writer === adoption.writer;
    const control = await this.store.head(field);
    if (control === null || control.version.counter !== counter) return false;
    const adopted = control.adopted ?? 0;
    const docs = adopted === 0 ? [] : await this.store.adoptions(field);
    if (docs.length !== adopted || docs.some((doc) => doc.counter !== counter))
      throw new EmbeddedInvariantError("chunked: an adoption log its control does not count");
    const held = docs.find((doc) => doc.index === adoption.index);
    if (held !== undefined)
      return held.digest === adoption.digest && held.writer === adoption.writer;
    if (adopted !== logged) return false;
    await this.store.insert("chunkAdoptions", { field, rowId, counter, ...adoption });
    await this.store.patch("chunkHeads", control._id, { adopted: adopted + 1 });
    return true;
  }
}
