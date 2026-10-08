import { IndexKey } from "../server/key";
import type { Doc, Id, MutationCtx } from "./server";

type Holder = Doc<"holders">;

/** A range `lo < key <= hi` of index keys on one topic; an empty `lo` reads from its beginning. */
export interface Range {
  readonly lo: ArrayBuffer;
  readonly hi: ArrayBuffer;
}

const INDEX = "by_topic_and_replicaid_and_lo_and_hi";

/**
 * A replica's holders on one topic, kept so the fan can find every one whose page holds a key.
 * Each holder keeps its page's own range (`own`) and is filed under its cluster's (`lo`, `hi`):
 * the union of the own ranges of the replica's holders it overlaps, transitively. Clusters on a
 * topic are disjoint, so the fan finds a key's one cluster by the nearest `lo` below it, and then
 * dirties only the members whose own range holds the key. A cluster keeps its range while any
 * member remains, which keeps clusters disjoint and only widens the walk, never what is dirtied.
 * A read of a whole prefix (empty `lo`) is its own cluster, which the fan always reads.
 */
export class Holders {
  constructor(private readonly ctx: MutationCtx) {}

  /** Files `range` on `topic` for `pageId`, merging every cluster it overlaps into one. */
  async place(
    replicaId: string,
    pageId: Id<"pages">,
    held: { topic: ArrayBuffer; table: string } & Range,
  ): Promise<void> {
    const own = { lo: held.lo, hi: held.hi };
    if (held.lo.byteLength === 0) {
      await this.ctx.db.insert("holders", { ...held, own, replicaId, pageId });
      return;
    }
    let cluster: Range = own;
    const absorbed = new Map<string, Holder>();
    for (let grew = true; grew;) {
      grew = false;
      const below = this.ctx.db
        .query("holders")
        .withIndex(INDEX, (q) =>
          q.eq("topic", held.topic).eq("replicaId", replicaId).lt("lo", cluster.hi),
        )
        .order("desc");
      for await (const other of below) {
        if (other.lo.byteLength === 0 || !Holders.crosses(other, cluster)) break;
        if (absorbed.has(other._id)) continue;
        absorbed.set(other._id, other);
        const union = Holders.union(cluster, other);
        grew ||= Holders.compare(union.hi, cluster.hi) > 0;
        cluster = union;
      }
    }
    for (const member of absorbed.values())
      if (!Holders.same(member, cluster))
        await this.ctx.db.patch("holders", member._id, { lo: cluster.lo, hi: cluster.hi });
    await this.ctx.db.insert("holders", { ...held, ...cluster, own, replicaId, pageId });
  }

  /** Whether `key` lies in `range`: past its `lo`, up to its `hi`. */
  static holds(range: Range, key: ArrayBuffer): boolean {
    return Holders.compare(range.lo, key) < 0 && Holders.compare(key, range.hi) <= 0;
  }

  /** Whether two ranges share a key. */
  static crosses(left: Range, right: Range): boolean {
    return Holders.compare(left.lo, right.hi) < 0 && Holders.compare(right.lo, left.hi) < 0;
  }

  static union(left: Range, right: Range): Range {
    return {
      lo: Holders.compare(left.lo, right.lo) <= 0 ? left.lo : right.lo,
      hi: Holders.compare(left.hi, right.hi) >= 0 ? left.hi : right.hi,
    };
  }

  static compare(left: ArrayBuffer, right: ArrayBuffer): number {
    return IndexKey.compare(new Uint8Array(left), new Uint8Array(right));
  }

  static #sameBytes(left: ArrayBuffer, right: ArrayBuffer): boolean {
    return Holders.compare(left, right) === 0;
  }

  static same(left: Range, right: Range): boolean {
    return Holders.#sameBytes(left.lo, right.lo) && Holders.#sameBytes(left.hi, right.hi);
  }
}
