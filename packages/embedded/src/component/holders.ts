import { IndexKey } from "../server/key";
import { internal } from "./_generated/api";
import type { Doc, Id, MutationCtx } from "./server";

type Holder = Doc<"holders">;
type Cluster = Doc<"clusters">;
type Held = { topic: ArrayBuffer; table: string } & Range;

/** A range `lo < key <= hi` of index keys on one topic; an empty `lo` reads from its beginning. */
export interface Range {
  readonly lo: ArrayBuffer;
  readonly hi: ArrayBuffer;
}

const INDEX = "by_topic_and_replicaid_and_parent_and_lo";

/**
 * Clusters one transaction merges: each reads and rewrites one cluster, well under Convex's
 * 16,000 writes and 32,000 documents scanned beside a page's 1,536 holders.
 */
const TRANSACTION_MERGES = 1_024;

/**
 * A replica's holders on one topic, kept so the fan can find every one whose page holds a key.
 * The holders whose ranges overlap, transitively, share a tree of clusters (`clusters`): its
 * root spans them all and the roots on a topic are disjoint, so the fan finds a key's one tree by
 * the nearest root `lo` below it. A merge sets the merged roots' `parent` and rewrites no holder;
 * a merged node keeps its range, which its siblings' never cross, so from the root the fan
 * descends only into the one child whose range holds the key, a walk as long as the tree's
 * rank. A cluster keeps its range while anything beneath it remains, which only widens the walk,
 * never what is dirtied. A read of a whole prefix (empty `lo`) belongs to no cluster: the fan
 * always reads it.
 *
 * A placement that bridges more roots than its transaction may merge merges a contiguous run of
 * them and is filed `pending`, out of every cluster; `rows.place` merges the rest in bounded
 * steps, files it, and then dirties its page, since a write fanned meanwhile could not find it.
 */
export class Holders {
  #merges = TRANSACTION_MERGES;
  readonly #waiting = new Set<Id<"pages">>();
  #sweeping = false;

  constructor(private readonly ctx: MutationCtx) {}

  /** Files `held` for `pageId`, merging every cluster it overlaps into one. */
  async place(replicaId: string, pageId: Id<"pages">, held: Held): Promise<void> {
    if (held.lo.byteLength === 0) {
      await this.ctx.db.insert("holders", { ...held, replicaId, pageId });
      return;
    }
    const cluster = await this.#join(replicaId, held);
    if (cluster !== undefined) {
      await this.ctx.db.insert("holders", { ...held, replicaId, pageId, cluster });
      return;
    }
    await this.ctx.db.insert("holders", { ...held, replicaId, pageId, pending: true });
    if (this.#waiting.has(pageId)) return;
    this.#waiting.add(pageId);
    await this.ctx.scheduler.runAfter(0, internal.rows.place, { pageId, settled: false });
  }

  /** Files a `pending` holder once its transaction can merge the rest; whether it did. */
  async settle(holder: Holder): Promise<boolean> {
    const cluster = await this.#join(holder.replicaId, holder);
    if (cluster === undefined) return false;
    await this.ctx.db.patch("holders", holder._id, { cluster, pending: undefined });
    return true;
  }

  /**
   * Merges the roots `held` crosses and answers the one that now holds it, counting it; or, when
   * more remain than this transaction may merge, merges the run it can and answers nothing.
   */
  async #join(replicaId: string, held: Held): Promise<Id<"clusters"> | undefined> {
    const take = this.#merges + 1;
    const run: Cluster[] = [];
    let reach: Range = { lo: held.lo, hi: held.hi };
    let complete = true;
    const below = this.ctx.db
      .query("clusters")
      .withIndex(INDEX, (q) =>
        q.eq("topic", held.topic).eq("replicaId", replicaId).eq("parent", null).lt("lo", held.hi),
      )
      .order("desc");
    // Disjoint roots descend in `hi` as in `lo`, so the ones the range reaches, transitively,
    // are a run from the top that ends at the first one it does not cross. Any prefix of that run
    // is contiguous among the roots, so merging it alone keeps the roots disjoint.
    for await (const other of below) {
      if (!Holders.crosses(other, reach)) break;
      if (run.length === take) {
        complete = false;
        break;
      }
      run.push(other);
      reach = Holders.union(reach, other);
    }
    const [first, ...rest] = run;
    if (first === undefined) {
      return await this.ctx.db.insert("clusters", {
        topic: held.topic,
        replicaId,
        parent: null,
        lo: held.lo,
        hi: held.hi,
        count: 1,
        rank: 0,
      });
    }
    if (!complete && rest.length === 0) return undefined;
    const root = rest.reduce((top, other) => (other.rank > top.rank ? other : top), first);
    let range: Range = complete ? { lo: held.lo, hi: held.hi } : root;
    let count = root.count + (complete ? 1 : 0);
    let rank = root.rank;
    for (const other of run) {
      range = Holders.union(range, other);
      if (other._id === root._id) continue;
      await this.ctx.db.patch("clusters", other._id, { parent: root._id });
      count += 1;
      if (other.rank === root.rank) rank = root.rank + 1;
    }
    this.#merges -= rest.length;
    await this.ctx.db.patch("clusters", root._id, { lo: range.lo, hi: range.hi, count, rank });
    return complete ? root._id : undefined;
  }

  /**
   * Deletes `holder` and releases its place in its cluster. A cluster left empty is deleted by
   * `rows.sweep`, which releases it from its parent in turn, so a removal reads one cluster
   * whatever the tree's height. Answers the cluster it read.
   */
  async remove(holder: Holder): Promise<Cluster | null> {
    await this.ctx.db.delete("holders", holder._id);
    if (holder.cluster === undefined) return null;
    const cluster = await this.ctx.db.get("clusters", holder.cluster);
    if (cluster === null) return null;
    await this.ctx.db.patch("clusters", cluster._id, { count: cluster.count - 1 });
    if (cluster.count > 1 || this.#sweeping) return cluster;
    this.#sweeping = true;
    await this.ctx.scheduler.runAfter(0, internal.rows.sweep, {});
    return cluster;
  }

  /**
   * About how many bytes a holder or cluster document reads as: its keys and a margin for its
   * other fields, which are bounded.
   */
  static bytes(document: { topic: ArrayBuffer } & Range): number {
    return document.topic.byteLength + document.lo.byteLength + document.hi.byteLength + 512;
  }

  /** Deletes up to `limit` empty clusters, releasing each from its parent; whether any were. */
  async sweep(limit: number): Promise<boolean> {
    const empty = await this.ctx.db
      .query("clusters")
      .withIndex("by_count", (q) => q.eq("count", 0))
      .take(limit);
    for (const cluster of empty) {
      await this.ctx.db.delete("clusters", cluster._id);
      if (cluster.parent === null) continue;
      const parent = await this.ctx.db.get("clusters", cluster.parent);
      if (parent !== null)
        await this.ctx.db.patch("clusters", parent._id, { count: parent.count - 1 });
    }
    return empty.length > 0;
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
