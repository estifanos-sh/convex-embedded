import type { WithoutSystemFields } from "convex/server";

import { Hasher, Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import { IndexKey } from "../server/key";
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

const LAYERS = "by_topic_and_layer_and_lo";
const SPANS = "by_topic_and_lo_and_hi";

/**
 * The holders on each topic, of every replica, kept so the fan finds exactly the ones whose page
 * holds a key. Holders of one range share it (`ranges`), and a topic's ranges are filed in layers,
 * each a range in the lowest layer none of whose ranges it crosses: a layer's ranges are
 * disjoint, so the one range of a layer that can hold a key is its last starting below it. A
 * stab costs a read a layer and the holders it finds, and the layers are as many as the most
 * distinct ranges that cross one another, whatever the pages and replicas holding them.
 */
export class Holders {
  constructor(
    private readonly ctx: MutationCtx,
    private readonly meter = new Meter(ctx),
  ) {}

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
    if (range === undefined) return false;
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

  /** The range `held` reads, filed in the lowest layer it fits when no holder reads it yet. */
  async #range(held: Held): Promise<Id<"ranges"> | undefined> {
    const db = this.ctx.db;
    const same = await db
      .query("ranges")
      .withIndex(SPANS, (q) => q.eq("topic", held.topic).eq("lo", held.lo).eq("hi", held.hi))
      .first();
    if (same !== null) return same._id;
    for (let layer = 0; ; layer += 1) {
      if (await this.meter.spent()) return undefined;
      const last = await db
        .query("ranges")
        .withIndex(LAYERS, (q) => q.eq("topic", held.topic).eq("layer", layer).lt("lo", held.hi))
        .order("desc")
        .first();
      if (last !== null && Holders.crosses(last, held)) continue;
      return await db.insert("ranges", { topic: held.topic, layer, lo: held.lo, hi: held.hi });
    }
  }

  /**
   * The ranges on `topic` holding `key`: in each layer, the last starting below it, when it
   * reaches the key.
   */
  async stab(topic: ArrayBuffer, key: ArrayBuffer): Promise<Spread[]> {
    const db = this.ctx.db;
    const top = await db
      .query("ranges")
      .withIndex(LAYERS, (q) => q.eq("topic", topic))
      .order("desc")
      .first();
    const out: Spread[] = [];
    for (let layer = 0; top !== null && layer <= top.layer; layer += 1) {
      const last = await db
        .query("ranges")
        .withIndex(LAYERS, (q) => q.eq("topic", topic).eq("layer", layer).lt("lo", key))
        .order("desc")
        .first();
      if (last !== null && Holders.holds(last, key)) out.push(last);
    }
    return out;
  }

  /** Deletes `holder`, and its range once no holder reads it. */
  async remove(holder: Holder): Promise<void> {
    await this.ctx.db.delete("holders", holder._id);
    const left = await this.ctx.db
      .query("holders")
      .withIndex("by_range", (q) => q.eq("range", holder.range))
      .first();
    if (left === null) await this.ctx.db.delete("ranges", holder.range);
  }

  /** Whether `key` lies in `range`: past its `lo`, up to its `hi`. */
  static holds(range: Range, key: ArrayBuffer): boolean {
    return Holders.compare(range.lo, key) < 0 && Holders.compare(key, range.hi) <= 0;
  }

  /** Whether two ranges share a key. */
  static crosses(left: Range, right: Range): boolean {
    return Holders.compare(left.lo, right.hi) < 0 && Holders.compare(right.lo, left.hi) < 0;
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
