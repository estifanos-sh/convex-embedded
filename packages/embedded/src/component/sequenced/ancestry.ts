import { Writer } from "../../sequence/id";
import type { Doc, MutationCtx, QueryCtx } from "../server";
import { Bytes } from "./bytes";
import type { Pairs } from "../../../../../docs/spec/sync/reclaim.yaml";

/**
 * The writers a replica's root pushed as before its current one ({@link Pairs}): a reclaim
 * gives the replica a fresh writer that takes every run, override and own-authored-delete mark of
 * the writers before it as its own, so a `B` of the fresh writer and the sequencer's placement of
 * its records read them as its own. Each writer's row names the one it succeeded, written by its
 * first admitted push and never changed, so reading it meets no other push.
 */
export class Ancestry {
  /** Each writer's ancestors read so far, nearest first. */
  readonly #chains = new Map<string, Writer[]>();
  readonly #filed = new Map<string, Promise<Doc<"ancestry"> | null>>();

  constructor(private readonly db: QueryCtx["db"]) {}

  /** The row `hex` is filed under, read once an `Ancestry`. */
  filed(hex: string): Promise<Doc<"ancestry"> | null> {
    const held =
      this.#filed.get(hex) ??
      this.db
        .query("ancestry")
        .withIndex("by_hex", (q) => q.eq("hex", hex))
        .unique();
    this.#filed.set(hex, held);
    return held;
  }

  /** The writers `writer`'s root pushed as before it, nearest first. */
  async of(writer: Writer): Promise<Writer[]> {
    const held = this.#chains.get(writer.hex);
    if (held !== undefined) return held;
    const chain: Writer[] = [];
    const seen = new Set([writer.hex]);
    let hex = writer.hex;
    for (;;) {
      const row = await this.filed(hex);
      if (row?.prior === undefined) break;
      const prior = new Writer(Bytes.of(row.prior));
      if (seen.has(prior.hex)) break;
      seen.add(prior.hex);
      chain.push(prior);
      hex = prior.hex;
    }
    this.#chains.set(writer.hex, chain);
    return chain;
  }

  /**
   * File `writer` under `root` on its first admitted push, beside the writer the root last pushed
   * as, which it succeeds.
   */
  static async file(
    this: void,
    db: MutationCtx["db"],
    root: string,
    writer: Writer,
  ): Promise<void> {
    const held = await db
      .query("ancestry")
      .withIndex("by_hex", (q) => q.eq("hex", writer.hex))
      .unique();
    if (held !== null) return;
    const last = await db
      .query("ancestry")
      .withIndex("by_root", (q) => q.eq("root", root))
      .order("desc")
      .first();
    await db.insert("ancestry", {
      root,
      writer: Bytes.buffer(writer.bytes),
      hex: writer.hex,
      ...(last === null ? {} : { prior: last.writer }),
    });
  }
}
