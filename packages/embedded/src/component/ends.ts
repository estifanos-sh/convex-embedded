import { hostedError } from "../lib/error";
import { LIMITS } from "../lib/limits";
import { DocumentSize } from "../lib/size";
import { IndexKey } from "../server/key";
import type { Doc, Id, MutationCtx } from "./server";

type End = Doc<"ends">;
type Entry = End["entries"][number];
type Spread = Doc<"ranges">;

/** A range about to be filed: its topic and keys. */
interface Filed {
  readonly topic: ArrayBuffer;
  readonly lo: ArrayBuffer;
  readonly hi: ArrayBuffer;
}

const LEVELS = "by_topic_and_level";
const GROUPS = "by_topic_and_hi_and_lo";
const EMPTY = new ArrayBuffer(0);

/**
 * The end keys of a topic's ranges in a B+-tree, each with the least `lo` of the ranges ending
 * there (`least`), so a stab finds every end at or past its key whose least is below it. A leaf
 * entry is one group of ranges ending at one key: its end key, its least and its least range
 * (`range`), which alone of its group names the leaf back (`leaf`). An inner entry is a child,
 * its `key` a separator (every end under the entries before it is below the key it was cut from,
 * the first entry's unused) and its `least` the least under the child; every node but the root
 * names its parent. Every node but the root holds `WIDTH / 2` to `WIDTH` entries, so a topic of
 * `n` end keys is at most `log2(n)` levels deep, and the root is the topic's one node at its
 * highest level.
 *
 * A key may be as long as a document admits, so a node keeps each key's first {@link PREFIX}
 * bytes: a kept key shorter than that is the key, and one of that length orders a key only where
 * the bytes it keeps differ from it. Where they do not, a stab descends, and at a leaf reads the
 * group's least range for its keys. Changes find nodes by ids, never by comparing keys: a range
 * finds its leaf through its group's least range or its previous group's, and climbs through
 * parents only while a least or a node's width moves (a split or merge naming its moved entries'
 * new node), or to keep the separator after a leaf it ends above its new last key.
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

  /**
   * The most bytes of a key a node keeps: a node of `WIDTH` entries, every id as long as Convex
   * mints one and a topic a SHA-256 digest, holding two keys an entry of this length is at most
   * Convex's document size.
   */
  static readonly PREFIX = Math.floor(
    (LIMITS.documentBytes -
      DocumentSize.measure(
        {
          topic: new ArrayBuffer(32),
          level: 0,
          parent: "_".repeat(LIMITS.longestId),
          entries: Array.from({ length: Ends.WIDTH }, () => ({
            key: EMPTY,
            least: EMPTY,
            child: "_".repeat(LIMITS.longestId),
            range: "_".repeat(LIMITS.longestId),
          })),
        },
        LIMITS.longestId,
      )) /
      (2 * Ends.WIDTH),
  );

  constructor(private readonly ctx: MutationCtx) {}

  /**
   * The end keys on `topic` past `after` (from the start without one) that are at or past `key`
   * and whose least is below it, of the first leaf holding any, in key order; none past the last.
   * It reads the path to `key` and to `after`, and below that only nodes over such an end, so each
   * call is one walk from the root over the tree as it stands.
   */
  async next(
    topic: ArrayBuffer,
    key: ArrayBuffer,
    after: ArrayBuffer | undefined,
  ): Promise<ArrayBuffer[]> {
    const root = await this.ctx.db
      .query("ends")
      .withIndex(LEVELS, (q) => q.eq("topic", topic))
      .order("desc")
      .first();
    return root === null ? [] : await this.#first(root, key, after);
  }

  async #first(
    node: End,
    key: ArrayBuffer,
    after: ArrayBuffer | undefined,
  ): Promise<ArrayBuffer[]> {
    const entries = node.entries;
    const found: ArrayBuffer[] = [];
    const start =
      node.level === 0
        ? 0
        : Math.max(
            Ends.#cover(entries, key),
            after === undefined ? 0 : Ends.#cover(entries, after),
          );
    for (const entry of entries.slice(start)) {
      if ((Ends.#order(entry.least, key) ?? -1) >= 0) continue;
      if (entry.child === undefined) {
        const hi = await this.#hit(entry, key, after);
        if (hi !== undefined) found.push(hi);
        continue;
      }
      const child = await this.ctx.db.get("ends", entry.child);
      if (child === null)
        throw hostedError("EMBEDDED_INVARIANT", "An end node's child is missing.");
      const under = await this.#first(child, key, after);
      if (under.length > 0) return under;
    }
    return found;
  }

  /** The end key of a leaf `entry` when its group holds `key` and ends past `after`. */
  async #hit(
    entry: Entry,
    key: ArrayBuffer,
    after: ArrayBuffer | undefined,
  ): Promise<ArrayBuffer | undefined> {
    const reaches = Ends.#order(entry.key, key);
    const past = after === undefined ? 1 : Ends.#order(entry.key, after);
    if ((reaches !== undefined && reaches < 0) || (past !== undefined && past <= 0))
      return undefined;
    if (
      reaches !== undefined &&
      past !== undefined &&
      Ends.#order(entry.least, key) !== undefined &&
      entry.key.byteLength < Ends.PREFIX
    )
      return entry.key;
    const range = await this.#range(entry);
    const holds =
      Ends.compare(range.hi, key) >= 0 &&
      (after === undefined || Ends.compare(range.hi, after) > 0) &&
      Ends.compare(range.lo, key) < 0;
    return holds ? range.hi : undefined;
  }

  /**
   * Inserts `filed` as its group's least range, below `least`, the group's least until now, or as
   * a new group when `least` is null; its id.
   */
  async lower(filed: Filed, least: Spread | null): Promise<Id<"ranges">> {
    const db = this.ctx.db;
    const { topic, lo, hi } = filed;
    if (least !== null) {
      const leaf = await this.#leaf(least);
      const before = Ends.#least(leaf.entries);
      const range = await db.insert("ranges", { topic, lo, hi, leaf: leaf._id });
      await db.patch("ranges", least._id, { leaf: undefined });
      const entry = leaf.entries[Ends.#at(leaf, least._id)];
      if (entry !== undefined) {
        entry.range = range;
        entry.least = Ends.#cut(lo);
      }
      await this.#settle(leaf, before);
      return range;
    }
    const previous = await db
      .query("ranges")
      .withIndex(GROUPS, (q) => q.eq("topic", topic).lt("hi", hi))
      .order("desc")
      .first();
    const neighbour =
      previous === null
        ? await db
            .query("ranges")
            .withIndex(GROUPS, (q) => q.eq("topic", topic).gt("hi", hi))
            .first()
        : previous.leaf === undefined
          ? await db
              .query("ranges")
              .withIndex(GROUPS, (q) => q.eq("topic", topic).eq("hi", previous.hi))
              .first()
          : previous;
    if (neighbour === null) {
      const leaf = await db.insert("ends", { topic, level: 0, entries: [] });
      const range = await db.insert("ranges", { topic, lo, hi, leaf });
      const entries = [{ key: Ends.#cut(hi), least: Ends.#cut(lo), range }];
      await db.patch("ends", leaf, { entries });
      return range;
    }
    const leaf = await this.#leaf(neighbour);
    const before = Ends.#least(leaf.entries);
    const range = await db.insert("ranges", { topic, lo, hi, leaf: leaf._id });
    const at = Ends.#at(leaf, neighbour._id) + (previous === null ? 0 : 1);
    leaf.entries.splice(at, 0, { key: Ends.#cut(hi), least: Ends.#cut(lo), range });
    if (at === leaf.entries.length - 1) await this.#separate(leaf, filed);
    await this.#settle(leaf, before);
    return range;
  }

  /**
   * Takes `dropped`, its group's least range, out of its leaf: the group's least is `least` now,
   * or the group is gone when `least` is null.
   */
  async raise(dropped: Spread, least: Spread | null): Promise<void> {
    const leaf = await this.#leaf(dropped);
    const before = Ends.#least(leaf.entries);
    const at = Ends.#at(leaf, dropped._id);
    const entry = leaf.entries[at];
    if (least === null) leaf.entries.splice(at, 1);
    else if (entry !== undefined) {
      entry.range = least._id;
      entry.least = Ends.#cut(least.lo);
      await this.ctx.db.patch("ranges", least._id, { leaf: leaf._id });
    }
    await this.#settle(leaf, before);
  }

  /**
   * Keeps the separator after `node`, whose last end key is `filed`'s `hi` now, above it: the entry
   * after the first ancestor not last in its node bounds `node`'s keys, and once a separator's own
   * key is dropped it may lie anywhere up to its subtree's first end, the next group's, which is
   * then its key again. With no next group `node` is the last leaf, and nothing bounds it.
   */
  async #separate(node: End, filed: Filed): Promise<void> {
    const db = this.ctx.db;
    const next = await db
      .query("ranges")
      .withIndex(GROUPS, (q) => q.eq("topic", filed.topic).gt("hi", filed.hi))
      .first();
    if (next === null) return;
    for (let child = node; child.parent !== undefined;) {
      const parent = await db.get("ends", child.parent);
      if (parent === null) return;
      const entry = parent.entries[Ends.#child(parent, child._id) + 1];
      if (entry !== undefined) {
        if ((Ends.#order(entry.key, filed.hi) ?? 0) > 0) return;
        entry.key = Ends.#cut(next.hi);
        await db.patch("ends", parent._id, { entries: parent.entries });
        return;
      }
      child = parent;
    }
  }

  /**
   * Writes `node`, changed from a node whose least was `before`, and climbs while its parent must
   * change too: a node past `WIDTH` splits in two, one under `WIDTH / 2` takes its neighbour's
   * entries (splitting again when they are too many), and a parent's entry takes its child's least.
   * A root's parent is unset or a node a shrinking root deleted.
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
      const parent = node.parent === undefined ? null : await db.get("ends", node.parent);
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
    const at = Ends.#child(parent, node._id);
    if (node.entries.length > Ends.WIDTH) {
      const right = node.entries.splice(Ends.#half(node.entries.length));
      await db.patch("ends", node._id, { entries: node.entries });
      entries.splice(at + 1, 0, await this.#split(node, right, parent._id));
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
    const separator = entries[left + 1]?.key;
    if (sibling === null || separator === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "An end node's neighbour is missing.");
    const [first, second] = left === at ? [node, sibling] : [sibling, node];
    const lead = second.entries[0];
    if (lead !== undefined && second.level > 0) lead.key = separator;
    const all = [...first.entries, ...second.entries];
    if (all.length <= Ends.WIDTH) {
      await db.patch("ends", first._id, { entries: all });
      await db.delete("ends", second._id);
      await this.#adopt(first._id, second.entries);
      entries.splice(left + 1, 1);
      Ends.#set(entries, left, all);
      return;
    }
    const half = all.length >> 1;
    const kept = all.slice(0, half);
    const moved = all.slice(half);
    await db.patch("ends", first._id, { entries: kept });
    await db.patch("ends", second._id, { entries: moved });
    if (half < first.entries.length)
      await this.#adopt(second._id, all.slice(half, first.entries.length));
    else await this.#adopt(first._id, all.slice(first.entries.length, half));
    Ends.#set(entries, left, kept);
    entries.splice(left + 1, 1, {
      key: Ends.#key(moved),
      least: Ends.#bound(moved),
      child: second._id,
    });
  }

  /** Files `right`, split off `node`, as a node of its own under `parent`: its entry there. */
  async #split(node: End, right: Entry[], parent: Id<"ends">): Promise<Entry> {
    const child = await this.ctx.db.insert("ends", {
      topic: node.topic,
      level: node.level,
      parent,
      entries: right,
    });
    await this.#adopt(child, right);
    return { key: Ends.#key(right), least: Ends.#bound(right), child };
  }

  /** Names `node` as the parent of the children, or the leaf of the groups, `entries` hold. */
  async #adopt(node: Id<"ends">, entries: readonly Entry[]): Promise<void> {
    const db = this.ctx.db;
    for (const entry of entries)
      if (entry.child !== undefined) await db.patch("ends", entry.child, { parent: node });
      else if (entry.range !== undefined) await db.patch("ranges", entry.range, { leaf: node });
  }

  /**
   * Writes the root: grown a level when past its width, gone when empty or one child's parent,
   * that child the root then.
   */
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
    const right = root.entries.splice(Ends.#half(root.entries.length));
    const top = await db.insert("ends", { topic: root.topic, level: root.level + 1, entries: [] });
    await db.patch("ends", root._id, { entries: root.entries, parent: top });
    const entry = await this.#split(root, right, top);
    await db.patch("ends", top, {
      entries: [{ key: EMPTY, least: Ends.#bound(root.entries), child: root._id }, entry],
    });
  }

  /**
   * Where a node of `count` entries splits: the larger half stays, so a split adopts the fewer,
   * and a leaf filled in key order holds 3 entries, not 2, which a stab and a place read fewer of.
   */
  static #half(count: number): number {
    return count - (count >> 1);
  }

  /** The leaf holding the group whose least range is `range`. */
  async #leaf(range: Spread): Promise<End> {
    const leaf = range.leaf === undefined ? null : await this.ctx.db.get("ends", range.leaf);
    if (leaf === null)
      throw hostedError("EMBEDDED_INVARIANT", "A group's least range names no end leaf.");
    return leaf;
  }

  /** The least range of the group a leaf `entry` stands for. */
  async #range(entry: Entry): Promise<Spread> {
    const range = entry.range === undefined ? null : await this.ctx.db.get("ranges", entry.range);
    if (range === null)
      throw hostedError("EMBEDDED_INVARIANT", "An end leaf names no least range.");
    return range;
  }

  /** Where `leaf` holds the group whose least range is `range`. */
  static #at(leaf: End, range: Id<"ranges">): number {
    const at = leaf.entries.findIndex((entry) => entry.range === range);
    if (at < 0) throw hostedError("EMBEDDED_INVARIANT", "An end leaf does not hold its group.");
    return at;
  }

  /** Where `parent` names `child`. */
  static #child(parent: End, child: Id<"ends">): number {
    const at = parent.entries.findIndex((entry) => entry.child === child);
    if (at < 0) throw hostedError("EMBEDDED_INVARIANT", "An end node's parent does not name it.");
    return at;
  }

  /** Sets the least of the entry at `at` to the least of `entries`. */
  static #set(entries: Entry[], at: number, under: readonly Entry[]): void {
    const entry = entries[at];
    if (entry !== undefined) entry.least = Ends.#bound(under);
  }

  /** The separator of a node holding `entries`, split off the right of another. */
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

  /** The least kept key, the kept part of the least key, since keeping a prefix keeps order. */
  static #least(entries: readonly Entry[]): ArrayBuffer | undefined {
    let least: ArrayBuffer | undefined;
    for (const entry of entries)
      if (least === undefined || Ends.compare(entry.least, least) < 0) least = entry.least;
    return least;
  }

  /**
   * The child entry that may hold `key` first: the last whose separator is surely at most it,
   * else the first.
   */
  static #cover(entries: readonly Entry[], key: ArrayBuffer): number {
    for (let at = entries.length - 1; at > 0; at -= 1) {
      const entry = entries[at];
      if (entry !== undefined && (Ends.#order(entry.key, key) ?? 1) <= 0) return at;
    }
    return 0;
  }

  /** What a node keeps of `key`. */
  static #cut(key: ArrayBuffer): ArrayBuffer {
    return key.byteLength <= Ends.PREFIX ? key : key.slice(0, Ends.PREFIX);
  }

  /** How the key `kept` was cut from orders against `key`, or `undefined` when it cannot tell. */
  static #order(kept: ArrayBuffer, key: ArrayBuffer): number | undefined {
    const order = Ends.compare(kept, key);
    if (kept.byteLength < Ends.PREFIX || key.byteLength < Ends.PREFIX) return order;
    return Ends.compare(kept, key.slice(0, Ends.PREFIX)) === 0 ? undefined : order;
  }

  static compare(left: ArrayBuffer, right: ArrayBuffer): number {
    return IndexKey.compare(new Uint8Array(left), new Uint8Array(right));
  }
}
