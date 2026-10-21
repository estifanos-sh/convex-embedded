import { hostedError } from "../lib/error";
import { IndexKey } from "../server/key";
import type { Doc, MutationCtx } from "./server";

type End = Doc<"ends">;
type Entry = End["entries"][number];

const LEVELS = "by_topic_and_level_and_key";
const FIRST = new ArrayBuffer(0);

/**
 * The end keys of a topic's ranges in a B+-tree, each with the least `lo` of the ranges ending
 * there (`least`), so a stab finds every end at or past its key whose least is below it. A leaf
 * entry is one end key; an inner entry is a child, its `key` the child's own `key` and its `least`
 * the least under the child. A node's `key` bounds the end keys under it from below, the first
 * node of each level bounding nothing (the empty key), so the node at a level holding a key is the
 * last whose `key` is at most it. Every node but the root holds `WIDTH / 2` to `WIDTH` entries,
 * so a topic of `n` end keys is at most `log2(n)` levels deep whatever order its ranges come and
 * go in, and the root is the topic's one node at its highest level. A stab reads down from the
 * root; a change reads the leaf holding its key by its level's index and climbs only while a
 * node's least moves or it leaves its width, writing only the nodes that changed, so concurrent
 * changes in different leaves read and write nothing in common.
 */
export class Ends {
  /**
   * The most entries a node holds. A stab reads a node a level, so a wider node reads fewer, but
   * two placements whose end keys land in one leaf conflict under Convex's OCC, so a wider leaf
   * conflicts more: 8 placements at once on a topic of 100 disjoint ranges conflicted 9% of the
   * time at 4, 15% at 8 and 43% at 32 (the stabtree spike, 2026-10-21).
   */
  static readonly WIDTH = 4;

  /** The fewest entries a node but the root holds. */
  static readonly #FEWEST = Ends.WIDTH / 2;

  constructor(private readonly ctx: MutationCtx) {}

  /**
   * The end keys on `topic` at or past `key` whose least is below it, in key order. A node is read
   * only when an entry above it holds such an end, or when it lies on the way to `key`.
   */
  async stab(topic: ArrayBuffer, key: ArrayBuffer): Promise<ArrayBuffer[]> {
    const out: ArrayBuffer[] = [];
    const root = await this.ctx.db
      .query("ends")
      .withIndex(LEVELS, (q) => q.eq("topic", topic))
      .order("desc")
      .first();
    if (root !== null) await this.#under(root, key, out);
    return out;
  }

  async #under(node: End, key: ArrayBuffer, out: ArrayBuffer[]): Promise<void> {
    const start = node.level === 0 ? Ends.#from(node.entries, key) : Ends.#cover(node.entries, key);
    for (const entry of node.entries.slice(start)) {
      if (Ends.compare(entry.least, key) >= 0) continue;
      if (entry.child === undefined) out.push(entry.key);
      else {
        const child = await this.ctx.db.get("ends", entry.child);
        if (child !== null) await this.#under(child, key, out);
      }
    }
  }

  /** Files `hi` with least `lo`, below the least it had when it had one. */
  async lower(topic: ArrayBuffer, hi: ArrayBuffer, lo: ArrayBuffer): Promise<void> {
    const leaf = await this.#node(topic, 0, hi);
    if (leaf === null) {
      await this.ctx.db.insert("ends", {
        topic,
        level: 0,
        key: FIRST,
        entries: [{ key: hi, least: lo }],
      });
      return;
    }
    const before = Ends.#least(leaf.entries);
    const at = Ends.#from(leaf.entries, hi);
    const entry = leaf.entries[at];
    if (entry !== undefined && Ends.compare(entry.key, hi) === 0) entry.least = lo;
    else leaf.entries.splice(at, 0, { key: hi, least: lo });
    await this.#settle(leaf, before);
  }

  /** Raises the least of `hi` to `lo`, or deletes `hi` when no range ends there. */
  async raise(topic: ArrayBuffer, hi: ArrayBuffer, lo: ArrayBuffer | undefined): Promise<void> {
    const leaf = await this.#node(topic, 0, hi);
    if (leaf === null) return;
    const before = Ends.#least(leaf.entries);
    const at = Ends.#from(leaf.entries, hi);
    const entry = leaf.entries[at];
    if (entry === undefined || Ends.compare(entry.key, hi) !== 0) return;
    if (lo === undefined) leaf.entries.splice(at, 1);
    else entry.least = lo;
    await this.#settle(leaf, before);
  }

  /**
   * Writes `node`, changed from a node whose least was `before`, and climbs while its parent must
   * change too: a node past `WIDTH` splits in two, one under `WIDTH / 2` takes its neighbour's
   * entries (splitting again when they are too many), and a parent's entry takes its child's least.
   */
  async #settle(changed: End, before: ArrayBuffer | undefined): Promise<void> {
    const db = this.ctx.db;
    for (let node = changed, least = before; ;) {
      const count = node.entries.length;
      const moved = !Ends.#same(least, Ends.#least(node.entries));
      if (!moved && count <= Ends.WIDTH && count >= Ends.#FEWEST) {
        await db.patch("ends", node._id, { entries: node.entries });
        return;
      }
      const parent = await this.#node(node.topic, node.level + 1, node.key);
      if (parent === null) {
        await this.#top(node);
        return;
      }
      least = Ends.#least(parent.entries);
      await this.#fit(node, parent);
      node = parent;
    }
  }

  /** Writes `node` back within its width and sets `parent`'s entries for it. */
  async #fit(node: End, parent: End): Promise<void> {
    const db = this.ctx.db;
    const entries = parent.entries;
    const at = Ends.#cover(entries, node.key);
    if (entries[at]?.child !== node._id)
      throw hostedError("EMBEDDED_INVARIANT", "An end node's parent does not name it.");
    if (node.entries.length > Ends.WIDTH) {
      const right = node.entries.splice(node.entries.length >> 1);
      await db.patch("ends", node._id, { entries: node.entries });
      const entry = await this.#split(node, right);
      entries.splice(at + 1, 0, entry);
      Ends.#set(entries, at, node.entries);
      return;
    }
    if (node.entries.length >= Ends.#FEWEST || entries.length === 1) {
      await db.patch("ends", node._id, { entries: node.entries });
      Ends.#set(entries, at, node.entries);
      return;
    }
    const left = at + 1 < entries.length ? at : at - 1;
    const other = entries[left === at ? at + 1 : left]?.child;
    const sibling = other === undefined ? null : await db.get("ends", other);
    if (sibling === null)
      throw hostedError("EMBEDDED_INVARIANT", "An end node's neighbour is missing.");
    const [first, second] = left === at ? [node, sibling] : [sibling, node];
    const all = [...first.entries, ...second.entries];
    if (all.length <= Ends.WIDTH) {
      await db.patch("ends", first._id, { entries: all });
      await db.delete("ends", second._id);
      entries.splice(left + 1, 1);
      Ends.#set(entries, left, all);
      return;
    }
    const half = all.length >> 1;
    const moved = all.slice(half);
    const key = Ends.#key(moved);
    await db.patch("ends", first._id, { entries: all.slice(0, half) });
    await db.patch("ends", second._id, { key, entries: moved });
    Ends.#set(entries, left, all.slice(0, half));
    entries.splice(left + 1, 1, { key, least: Ends.#bound(moved), child: second._id });
  }

  /** Files `right`, split off `node`, as a node of its own: its parent's entry for it. */
  async #split(node: End, right: Entry[]): Promise<Entry> {
    const key = Ends.#key(right);
    const child = await this.ctx.db.insert("ends", {
      topic: node.topic,
      level: node.level,
      key,
      entries: right,
    });
    return { key, least: Ends.#bound(right), child };
  }

  /** Writes the root: grown a level when past its width, gone when empty or one child's parent. */
  async #top(root: End): Promise<void> {
    const db = this.ctx.db;
    if (root.entries.length === 0 || (root.level > 0 && root.entries.length === 1)) {
      await db.delete("ends", root._id);
      return;
    }
    if (root.entries.length <= Ends.WIDTH) {
      await db.patch("ends", root._id, { entries: root.entries });
      return;
    }
    const right = root.entries.splice(root.entries.length >> 1);
    await db.patch("ends", root._id, { entries: root.entries });
    const entry = await this.#split(root, right);
    await db.insert("ends", {
      topic: root.topic,
      level: root.level + 1,
      key: FIRST,
      entries: [{ key: FIRST, least: Ends.#bound(root.entries), child: root._id }, entry],
    });
  }

  /** The node at `level` holding `key`: the last whose own key is at most it. */
  async #node(topic: ArrayBuffer, level: number, key: ArrayBuffer): Promise<End | null> {
    return await this.ctx.db
      .query("ends")
      .withIndex(LEVELS, (q) => q.eq("topic", topic).eq("level", level).lte("key", key))
      .order("desc")
      .first();
  }

  /** Sets the least of the entry at `at` to the least of `entries`. */
  static #set(entries: Entry[], at: number, under: readonly Entry[]): void {
    const entry = entries[at];
    if (entry !== undefined) entry.least = Ends.#bound(under);
  }

  /** The key of a node holding `entries`, split off the right of another. */
  static #key(entries: readonly Entry[]): ArrayBuffer {
    const first = entries[0];
    if (first === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "An end node split into an empty half.");
    return first.key;
  }

  static #bound(entries: readonly Entry[]): ArrayBuffer {
    const least = Ends.#least(entries);
    if (least === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "An end node split into an empty half.");
    return least;
  }

  static #same(left: ArrayBuffer | undefined, right: ArrayBuffer | undefined): boolean {
    if (left === undefined || right === undefined) return left === right;
    return Ends.compare(left, right) === 0;
  }

  static #least(entries: readonly Entry[]): ArrayBuffer | undefined {
    let least: ArrayBuffer | undefined;
    for (const entry of entries)
      if (least === undefined || Ends.compare(entry.least, least) < 0) least = entry.least;
    return least;
  }

  /** The first entry whose key is at least `key`. */
  static #from(entries: readonly Entry[], key: ArrayBuffer): number {
    let low = 0;
    let high = entries.length;
    while (low < high) {
      const middle = (low + high) >> 1;
      const entry = entries[middle];
      if (entry !== undefined && Ends.compare(entry.key, key) < 0) low = middle + 1;
      else high = middle;
    }
    return low;
  }

  /** The child entry whose keys hold `key`: the last whose key is at most it, else the first. */
  static #cover(entries: readonly Entry[], key: ArrayBuffer): number {
    let low = 1;
    let high = entries.length;
    while (low < high) {
      const middle = (low + high) >> 1;
      const entry = entries[middle];
      if (entry !== undefined && Ends.compare(entry.key, key) <= 0) low = middle + 1;
      else high = middle;
    }
    return low - 1;
  }

  static compare(left: ArrayBuffer, right: ArrayBuffer): number {
    return IndexKey.compare(new Uint8Array(left), new Uint8Array(right));
  }
}
