import { IndexKey } from "../server/key";
import type { Doc, Id, MutationCtx } from "./server";

type Holder = Doc<"holders">;
type Cluster = Doc<"clusters">;

/** A range `lo < key <= hi` of index keys on one topic; an empty `lo` reads from its beginning. */
export interface Range {
  readonly lo: ArrayBuffer;
  readonly hi: ArrayBuffer;
}

/**
 * A replica's holders on one topic, kept so the fan can find every one whose page holds a key.
 * Each holder keeps its page's own range and belongs to a cluster (`clusters`): the union of the
 * ranges of the replica's holders it overlaps, transitively. Clusters on a topic are disjoint, so
 * the fan finds a key's one cluster by the nearest `lo` below it, and then dirties only the
 * members whose range holds the key. A cluster keeps its range while any member remains, which
 * keeps clusters disjoint and only widens the walk, never what is dirtied. A read of a whole
 * prefix (empty `lo`) belongs to no cluster: the fan always reads it.
 *
 * A placement merges the clusters it crosses into the largest of them and moves only the members
 * of the smaller ones, so a holder moves each time its cluster at least doubles: placing `n`
 * holders costs `O(n log n)` moves, never a rewrite of every member at every placement.
 */
export class Holders {
  constructor(private readonly ctx: MutationCtx) {}

  /** Files `range` on `topic` for `pageId`, merging every cluster it overlaps into one. */
  async place(
    replicaId: string,
    pageId: Id<"pages">,
    held: { topic: ArrayBuffer; table: string } & Range,
  ): Promise<void> {
    if (held.lo.byteLength === 0) {
      await this.ctx.db.insert("holders", { ...held, replicaId, pageId });
      return;
    }
    let range: Range = { lo: held.lo, hi: held.hi };
    const crossed: Cluster[] = [];
    const below = this.ctx.db
      .query("clusters")
      .withIndex("by_topic_and_replicaid_and_lo", (q) =>
        q.eq("topic", held.topic).eq("replicaId", replicaId).lt("lo", held.hi),
      )
      .order("desc");
    // Disjoint clusters descend in `hi` as in `lo`, so the ones the range reaches, transitively,
    // are a run from the top that ends at the first one it does not cross.
    for await (const other of below) {
      if (!Holders.crosses(other, range)) break;
      crossed.push(other);
      range = Holders.union(range, other);
    }
    const survivor = crossed.reduce<Cluster | undefined>(
      (largest, other) => (largest === undefined || other.size > largest.size ? other : largest),
      undefined,
    );
    if (survivor === undefined) {
      const cluster = await this.ctx.db.insert("clusters", {
        topic: held.topic,
        replicaId,
        ...range,
        size: 1,
      });
      await this.ctx.db.insert("holders", { ...held, replicaId, pageId, cluster });
      return;
    }
    let size = survivor.size + 1;
    for (const other of crossed) {
      if (other._id === survivor._id) continue;
      const members = await this.ctx.db
        .query("holders")
        .withIndex("by_cluster", (q) => q.eq("cluster", other._id))
        .collect();
      for (const member of members)
        await this.ctx.db.patch("holders", member._id, { cluster: survivor._id });
      size += other.size;
      await this.ctx.db.delete("clusters", other._id);
    }
    await this.ctx.db.patch("clusters", survivor._id, { lo: range.lo, hi: range.hi, size });
    await this.ctx.db.insert("holders", { ...held, replicaId, pageId, cluster: survivor._id });
  }

  /** Deletes `holder`, and its cluster with its last member. */
  async remove(holder: Holder): Promise<void> {
    await this.ctx.db.delete("holders", holder._id);
    if (holder.cluster === undefined) return;
    const cluster = await this.ctx.db.get("clusters", holder.cluster);
    if (cluster === null) return;
    if (cluster.size <= 1) await this.ctx.db.delete("clusters", cluster._id);
    else await this.ctx.db.patch("clusters", cluster._id, { size: cluster.size - 1 });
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

  /** The identity of a page's read: its topic, table and range. */
  static key(held: { topic: ArrayBuffer; table: string } & Range): string {
    const hex = (bytes: ArrayBuffer) =>
      Array.from(new Uint8Array(bytes), (byte) => byte.toString(16).padStart(2, "0")).join("");
    return `${hex(held.topic)}:${hex(held.lo)}:${hex(held.hi)}:${held.table}`;
  }
}
