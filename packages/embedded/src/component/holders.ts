import type { WithoutSystemFields } from "convex/server";

import { sha256Text } from "../lib/sha";
import { IndexKey } from "../server/key";
import { internal } from "./_generated/api";
import { Allowance } from "./allowance";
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

/** Clusters one transaction merges, beside what its allowance lets it read and write. */
const TRANSACTION_MERGES = 1_024;

/** Roots one range of a placement reads. */
const ROOTS = 64;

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
 * A placement that bridges more roots than its transaction may merge or read merges the
 * contiguous run it read and is filed `pending`, out of every cluster; `rows.place` merges the
 * rest in bounded steps, files it, and then dirties its page, since a write fanned meanwhile
 * could not find it.
 */
export class Holders {
  #merges = TRANSACTION_MERGES;
  readonly #waiting = new Set<Id<"pages">>();
  #sweeping = false;

  constructor(
    private readonly ctx: MutationCtx,
    private readonly allowance = new Allowance(),
  ) {}

  /** Files `held` for `pageId` under `generation`, merging every cluster it overlaps into one. */
  async place(
    replicaId: string,
    pageId: Id<"pages">,
    held: Held,
    generation: number,
  ): Promise<void> {
    const document = { ...held, replicaId, pageId, generation, digest: Holders.digest(held) };
    if (held.lo.byteLength === 0) {
      await this.#insert(document);
      return;
    }
    const cluster = await this.#join(replicaId, held);
    if (cluster !== undefined) {
      await this.#insert({ ...document, cluster });
      return;
    }
    await this.#insert({ ...document, pending: true });
    if (this.#waiting.has(pageId)) return;
    this.#waiting.add(pageId);
    await this.ctx.scheduler.runAfter(0, internal.rows.place, { pageId, settled: false });
  }

  async #insert(document: WithoutSystemFields<Holder>): Promise<void> {
    await this.ctx.db.insert("holders", document);
    this.allowance.wrote(document);
  }

  /** Files a `pending` holder once its transaction can merge the rest; whether it did. */
  async settle(holder: Holder): Promise<boolean> {
    const cluster = await this.#join(holder.replicaId, holder);
    if (cluster === undefined) return false;
    await this.ctx.db.patch("holders", holder._id, { cluster, pending: undefined });
    this.allowance.wrote(holder);
    return true;
  }

  /**
   * The roots `held` reaches, transitively, from the top: up to `take` of them, read in ranges
   * the allowance admits. Disjoint roots descend in `hi` as in `lo`, so they are a run from the
   * top that ends at the first one it does not cross, and any prefix of it is contiguous among
   * the roots, so merging a prefix alone keeps the roots disjoint. `complete` is whether the run
   * read is the whole of it.
   */
  async #reach(
    replicaId: string,
    held: Held,
    take: number,
  ): Promise<{ run: Cluster[]; complete: boolean }> {
    const run: Cluster[] = [];
    let reach: Range = { lo: held.lo, hi: held.hi };
    let below = held.hi;
    for (;;) {
      const room = this.allowance.room(Math.min(ROOTS, take - run.length + 1));
      if (room === 0) return { run, complete: false };
      const bound = below;
      const roots = await this.ctx.db
        .query("clusters")
        .withIndex(INDEX, (q) =>
          q.eq("topic", held.topic).eq("replicaId", replicaId).eq("parent", null).lt("lo", bound),
        )
        .order("desc")
        .take(room);
      this.allowance.read(roots);
      for (const other of roots) {
        if (!Holders.crosses(other, reach)) return { run, complete: true };
        if (run.length === take) return { run, complete: false };
        run.push(other);
        reach = Holders.union(reach, other);
        below = other.lo;
      }
      if (roots.length < room) return { run, complete: true };
    }
  }

  /**
   * Merges the roots `held` crosses and answers the one that now holds it, counting it; or, when
   * more remain than this transaction may merge or read, merges the run it read and answers
   * nothing.
   */
  async #join(replicaId: string, held: Held): Promise<Id<"clusters"> | undefined> {
    const { run, complete } = await this.#reach(replicaId, held, this.#merges + 1);
    const [first, ...rest] = run;
    if (first === undefined) {
      if (!complete) return undefined;
      const document = {
        topic: held.topic,
        replicaId,
        parent: null,
        lo: held.lo,
        hi: held.hi,
        count: 1,
        rank: 0,
      };
      this.allowance.wrote(document);
      return await this.ctx.db.insert("clusters", document);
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
      this.allowance.wrote(other);
      count += 1;
      if (other.rank === root.rank) rank = root.rank + 1;
    }
    this.#merges -= rest.length;
    const merged = { lo: range.lo, hi: range.hi, count, rank };
    await this.ctx.db.patch("clusters", root._id, merged);
    this.allowance.wrote({ ...root, ...merged });
    return complete ? root._id : undefined;
  }

  /**
   * Deletes `holder` and releases its place in its cluster. A cluster left empty is deleted by
   * `rows.sweep`, which releases it from its parent in turn, so a removal reads one cluster
   * whatever the tree's height.
   */
  async remove(holder: Holder): Promise<void> {
    await this.ctx.db.delete("holders", holder._id);
    this.allowance.wrote(holder);
    if (holder.cluster === undefined) return;
    const cluster = await this.ctx.db.get("clusters", holder.cluster);
    this.allowance.read(cluster === null ? [] : [cluster]);
    if (cluster === null) return;
    await this.ctx.db.patch("clusters", cluster._id, { count: cluster.count - 1 });
    this.allowance.wrote(cluster);
    if (cluster.count > 1 || this.#sweeping) return;
    this.#sweeping = true;
    await this.ctx.scheduler.runAfter(0, internal.rows.sweep, {});
  }

  /** Deletes the empty clusters its allowance admits, releasing each from its parent; whether any were. */
  async sweep(): Promise<boolean> {
    const room = this.allowance.room(ROOTS);
    if (room === 0) return true;
    const empty = await this.ctx.db
      .query("clusters")
      .withIndex("by_count", (q) => q.eq("count", 0))
      .take(room);
    this.allowance.read(empty);
    for (const cluster of empty) {
      if (this.allowance.spent) return true;
      await this.ctx.db.delete("clusters", cluster._id);
      this.allowance.wrote(cluster);
      if (cluster.parent === null) continue;
      const parent = await this.ctx.db.get("clusters", cluster.parent);
      this.allowance.read(parent === null ? [] : [parent]);
      if (parent === null) continue;
      await this.ctx.db.patch("clusters", parent._id, { count: parent.count - 1 });
      this.allowance.wrote(parent);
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

  /** The digest of a page's read, which its page's next run finds it by. */
  static digest(held: Held): string {
    return sha256Text(Holders.key(held));
  }

  /** The identity of a page's read: its topic, table and range. */
  static key(held: Held): string {
    const hex = (bytes: ArrayBuffer) =>
      Array.from(new Uint8Array(bytes), (byte) => byte.toString(16).padStart(2, "0")).join("");
    return `${hex(held.topic)}:${hex(held.lo)}:${hex(held.hi)}:${held.table}`;
  }
}
