import { Writer } from "../../sequence/id";
import { Hex } from "../../lib/digest";
import type { MutationCtx, QueryCtx } from "../server";
import { Bytes } from "./bytes";
import type { Bound } from "../../../../../docs/spec/mutations/admission.yaml";
import type { Front } from "../../../../../docs/spec/fields/conflicts.yaml";
import type { Moved } from "../../../../../docs/spec/sync/peers.yaml";
import type { Diverged } from "../../../../../docs/spec/sync/drift.yaml";

/** {@link Moved}: the writer that succeeded another, and the push of the one it succeeded that
 * its push 0 took over. */
export interface Successor {
  readonly writer: Writer;
  readonly from: number;
}

/**
 * The writers a replica's root pushed as ({@link Bound}): each filed under the root its first
 * admitted push named, beside the one it succeeded, never changed after.
 */
export class Ancestry {
  constructor(private readonly db: MutationCtx["db"]) {}

  /**
   * File `writer` under `root` on its first admitted push, the one that inserts its admission
   * row, beside the writer the root last pushed as, which it succeeds; registered under
   * `identity` at its commit, from `low`, the low that push stated ({@link Front}), and with the
   * retired writer's push its push 0 took over where its push stated one ({@link Moved}). The writer is
   * its store's partition's and {@link Bound} admits it under that identity alone, so keyed on the
   * writer a store registers once per principal; only a reset removes the row, with the
   * admission row.
   */
  async file(
    root: string,
    writer: Writer,
    identity: string | undefined,
    { low: base, from }: { readonly low?: number | undefined; readonly from?: number | undefined },
  ): Promise<void> {
    const last = await this.db
      .query("ancestry")
      .withIndex("by_root", (q) => q.eq("root", root))
      .order("desc")
      .first();
    await this.db.insert("ancestry", {
      root,
      writer: Bytes.buffer(writer.bytes),
      hex: writer.hex,
      ...(last === null ? {} : { prior: last.writer }),
      ...(identity === undefined ? {} : { identity, ts: this.db.vars.commitTs }),
      ...(base === undefined ? {} : { base }),
      ...(from === undefined || last === null ? {} : { from }),
    });
  }

  /** {@link Diverged}: whether the writer `hex` spells was filed: its first admitted push stands,
   * read where no later push writes. */
  static async filed(db: QueryCtx["db"], hex: string): Promise<boolean> {
    const row = await db
      .query("ancestry")
      .withIndex("by_hex", (q) => q.eq("hex", hex))
      .first();
    return row !== null;
  }

  /** {@link Moved}: the writer that succeeded the one `hex` spells under its root, where its
   * push 0 took over that writer's pushes. */
  static async next(db: QueryCtx["db"], hex: string): Promise<Successor | undefined> {
    const prior = Hex.decode(hex);
    if (prior === undefined) return undefined;
    const row = await db
      .query("ancestry")
      .withIndex("by_prior", (q) => q.eq("prior", Bytes.buffer(prior)))
      .first();
    if (row?.from === undefined) return undefined;
    return { writer: new Writer(Bytes.of(row.writer)), from: row.from };
  }
}
