import type { WithoutSystemFields } from "convex/server";

import { Hasher, Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import { IndexKey } from "../server/key";
import { Ends } from "./ends";
import { Meter } from "./meter";
import type { Doc, Id, MutationCtx } from "./server";

type Holder = Doc<"holders">;
type Spread = Doc<"ranges">;
type Held = { topic: ArrayBuffer; table: string } & Range;

/** A range `lo < key <= hi` of index keys on one topic; an empty `lo` reads from its beginning. */
export interface Range {
  readonly lo: ArrayBuffer;
  readonly hi: ArrayBuffer;
}

const GROUPS = "by_topic_and_hi_and_lo";

/**
 * The holders on each topic, of every replica, kept so the fan finds exactly the ones whose page
 * holds a key. Holders of one range share it (`ranges`), and the ranges ending at one key are a
 * group that never moves, whose least `lo` the topic's end tree holds (`Ends`): a key lies in one
 * of a group's ranges exactly when the group ends at or past it and its least is below it. A stab
 * walks the tree from its root to each group it hits in turn and reads the ranges it finds; a range
 * placed below its group's least, or dropped as its least, writes its group's leaf and climbs only
 * while a least or a node's width moves, and any other range touches no node.
 */
export class Holders {
  readonly #ends: Ends;

  constructor(
    private readonly ctx: MutationCtx,
    private readonly meter = new Meter(ctx),
  ) {
    this.#ends = new Ends(ctx);
  }

  /**
   * Files `held` for `pageId` under `generation`, in the range it reads, filed first when no
   * holder reads it; whether it did. Once the meter is spent it files nothing.
   */
  async place(
    replicaId: string,
    pageId: Id<"pages">,
    held: Held,
    generation: number,
  ): Promise<boolean> {
    if (await this.meter.spent()) return false;
    const range = await this.#range(held);
    const document = {
      ...held,
      replicaId,
      pageId,
      generation,
      range,
      digest: Holders.digest(held),
    };
    await this.#insert(document);
    return true;
  }

  async #insert(document: WithoutSystemFields<Holder>): Promise<void> {
    await this.ctx.db.insert("holders", document);
  }

  /**
   * The range `held` reads, filed in its group when no holder reads it yet. Only the group's
   * ranges at or below `lo` are read, so a range above its group's least reads one.
   */
  async #range(held: Held): Promise<Id<"ranges">> {
    const { topic, lo, hi } = held;
    const below = await this.ctx.db
      .query("ranges")
      .withIndex(GROUPS, (q) => q.eq("topic", topic).eq("hi", hi).lte("lo", lo))
      .order("desc")
      .first();
    if (below !== null && Holders.compare(below.lo, lo) === 0) return below._id;
    if (below !== null) return await this.ctx.db.insert("ranges", { topic, lo, hi });
    const least = await this.ctx.db
      .query("ranges")
      .withIndex(GROUPS, (q) => q.eq("topic", topic).eq("hi", hi))
      .first();
    return await this.#ends.lower({ topic, lo, hi }, least);
  }

  /**
   * The ranges on `topic` holding `key`: group by group in end key order, each group's from its
   * highest `lo` down, so dropping them in this order moves the group's least only at its last.
   * The groups of each leaf are found by a walk from the tree's root past the last group's end,
   * so the tree may change under the ranges handed out, and a caller may stop at any range and
   * stab again later.
   */
  async *stab(topic: ArrayBuffer, key: ArrayBuffer): AsyncGenerator<Spread> {
    for (let after: ArrayBuffer | undefined; ;) {
      const ends = await this.#ends.next(topic, key, after);
      for (const hi of ends)
        yield* this.ctx.db
          .query("ranges")
          .withIndex(GROUPS, (q) => q.eq("topic", topic).eq("hi", hi).lt("lo", key))
          .order("desc");
      after = ends[ends.length - 1];
      if (after === undefined) return;
    }
  }

  /** Deletes `holder`, and its range once no holder reads it. */
  async remove(holder: Holder): Promise<void> {
    await this.ctx.db.delete("holders", holder._id);
    const left = await this.ctx.db
      .query("holders")
      .withIndex("by_range", (q) => q.eq("range", holder.range))
      .first();
    if (left !== null) return;
    const range = await this.ctx.db.get("ranges", holder.range);
    if (range !== null) await this.drop(range);
  }

  /** Deletes `range`, raising its group's least in the tree when it was the least. */
  async drop(range: Spread): Promise<void> {
    await this.ctx.db.delete("ranges", range._id);
    const least = await this.ctx.db
      .query("ranges")
      .withIndex(GROUPS, (q) => q.eq("topic", range.topic).eq("hi", range.hi))
      .first();
    if (least !== null && Holders.compare(least.lo, range.lo) < 0) return;
    await this.#ends.raise(range, least);
  }

  /** Whether `key` lies in `range`: past its `lo`, up to its `hi`. */
  static holds(range: Range, key: ArrayBuffer): boolean {
    return Holders.compare(range.lo, key) < 0 && Holders.compare(key, range.hi) <= 0;
  }

  static compare(left: ArrayBuffer, right: ArrayBuffer): number {
    return IndexKey.compare(new Uint8Array(left), new Uint8Array(right));
  }

  /** The digest of a page's read, which its page's next run finds it by. */
  static digest(held: Held): string {
    return Hex.encode(new Hasher(Domain.HOLDER).text(Holders.key(held)).finish());
  }

  /** The identity of a page's read: its topic, table and range. */
  static key(held: Held): string {
    const { encode } = Hex;
    return `${encode(held.topic)}:${encode(held.lo)}:${encode(held.hi)}:${held.table}`;
  }
}
