/**
 * One container of a field as a fold moves it: the {@link Container} as its reader read it and the
 * fold that applies records to it, whose journal puts back a record another container of the same
 * write refuses, and `S` read as its fold holds it.
 *
 * Its value is spliced from the row's ({@link Part.spliced}): the row holds the value the chunks
 * rendered as the field opened, so only the chunks this reader read render again and every other
 * one's part of the row's value stands as it was. A text's, rich text's and list's part is as many
 * chars or items as its router entry counts; a keyed container's, the entries of the row's value
 * whose names its chunk holds; a tree's nodes are placed again only where a chunk an op reached
 * lost, gained or moved them.
 */
import { ConvexError, type Value } from "convex/values";

import { EmbeddedInvalidArgumentError, EmbeddedInvariantError } from "../../lib/error";
import { Chunk } from "../../sequence/chunk/codec";
import { type Address, Fold, type Next, type Folded, type View } from "../../sequence/chunk/fold";
import { type Item, ItemId } from "../../sequence/chunk/items";
import { type Inc, Key, Runs } from "../../sequence/chunk/key";
import { Keyeds } from "../../sequence/chunk/keyed";
import { List, PLAIN } from "../../sequence/chunk/list";
import type { KeyMaps } from "../../sequence/chunk/map";
import { Marks, type Stretches } from "../../sequence/chunk/marks";
import type { Op } from "../../sequence/chunk/op";
import type { Rank } from "../../sequence/chunk/rank";
import type { Router } from "../../sequence/chunk/router";
import { type Front, type Slot, Slots } from "../../sequence/chunk/slots";
import { Scalars, type Span } from "../../sequence/chunk/text";
import type { Applied } from "../../sequence/chunk/valued";
import { Values } from "../../sequence/values";
import { BOUND, type Container } from "./container";

/** Where a chunk's part of a container's value comes from: the chunk, when this reader read it,
 * or chars or items `from` to `to` of the row's value. */
type Piece = { readonly chunk: Chunk } | { readonly from: number; readonly to: number };

/** A tree's node as a splice moves it: its rendered object less its `children`, and those. */
interface Branch {
  readonly id: string;
  shown: Record<string, Value>;
  children: Branch[];
}

/** An item where a chunk an op reached holds it. */
interface Keyed {
  readonly key: Span;
  readonly item: Item;
}

const unread = (): never => {
  throw new EmbeddedInvariantError("chunked: a chunk neither read nor in the row's value");
};

const sameKey = (a: Span, b: Span): boolean => a.off === b.off && Runs.equal(a.run, b.run);

export class Part {
  #fold: Fold;
  /** The router as the container stood when its field opened, by which the row's value splits
   * into each chunk's part. */
  readonly #before: Router;

  constructor(
    readonly address: Address,
    readonly container: Container,
    private readonly maps: KeyMaps,
  ) {
    this.#before = container.router.clone();
    this.#fold = this.#open();
  }

  get fold(): Fold {
    return this.#fold;
  }

  #open(): Fold {
    const container = this.container;
    return new Fold(
      container.content,
      container.router.clone(),
      this.maps,
      container.reader,
      container.index.clone(),
      container.directory.clone(),
      container.kind,
      container.valued.clone(),
    );
  }

  /** One record's ops on this container, or the fold's refusal, the record put back. */
  record(ops: readonly Op[], own: number, rank?: Rank): Error | undefined {
    this.#fold.ranked(rank);
    try {
      const refused = this.#fold.record(ops, [own]);
      if (refused !== undefined || !this.#fold.marked) return refused;
      this.#fold.revert();
      return new ConvexError({ code: "EMBEDDED_REJECTED" });
    } finally {
      this.#fold.ranked(undefined);
    }
  }

  /** The keyed chunks this container's finish writes drop each principal's floors at or below its
   * front. */
  collect(fronts: readonly Front[]): void {
    this.#fold.collect(fronts);
  }

  /** The last record put back, as its fold's journal holds it. */
  undo(): void {
    this.#fold.revert();
  }

  /** The container as `S` holds it: the fold's own objects, read through, never written. */
  get view(): View {
    return this.#fold.view();
  }

  /** Writes back what the fold touched, re-keying and splitting past {@link BOUND}, at
   * `version`. */
  finish(next: Next, version: number): { folded: Folded; applied: Applied } {
    const folded = this.#fold.finish(BOUND, next, version);
    const reader = this.container.reader;
    const applied = folded.counts.empty
      ? { written: [], dropped: [] }
      : folded.valued.apply(
          folded.counts,
          (number) =>
            folded.values.find((values) => values.number === number) ??
            reader.values?.(number) ??
            unread(),
          BOUND,
          next,
          version,
        );
    this.container.wrote(
      folded.chunks,
      folded.ids,
      folded.slots,
      folded.router,
      folded.index,
      folded.directory,
      folded.encoded,
      applied.written,
      folded.valued,
      applied.dropped,
    );
    this.#fold = this.#open();
    return { folded, applied };
  }

  /** The container's value as `S` holds it before the fold's finish, from `old`, its value as the
   * row held it when the field opened: a keyed container's own, each nested container's key its
   * presence, which the field places. None when a tree's node stands again whose subtree no chunk
   * this reader read names ({@link Part.#tree}). */
  spliced(old: Value): Value | undefined {
    switch (this.container.content) {
      case "text":
        return this.#text(old);
      case "marks":
        return this.#marks(old);
      case "list":
        return this.#list(old);
      case "keyed":
        return this.#keyed(old);
      case "tree":
        return this.#tree(old);
    }
  }

  /** Each chunk's part in router order: the chunk when this reader read it, else its chars or
   * items of the row's value, by the router as the field opened. */
  #pieces(): Piece[] {
    const at = new Map<Inc, readonly [number, number]>();
    let offset = 0;
    for (const entry of this.#before.entries) {
      at.set(entry.inc, [offset, offset + entry.chars]);
      offset += entry.chars;
    }
    return this.#fold.router.entries.map((entry): Piece => {
      const chunk = this.container.chunk(entry.inc);
      if (chunk !== undefined) return { chunk };
      const [from, to] = at.get(entry.inc) ?? unread();
      return { from, to };
    });
  }

  /** The text of `pieces`, and where each part of the row's value stands in it. */
  static #joined(
    old: string,
    pieces: readonly Piece[],
  ): [string, { readonly from: number; readonly to: number; readonly base: number }[]] {
    let out = "";
    let base = 0;
    let scalar = 0;
    let unit = 0;
    const olds: { from: number; to: number; base: number }[] = [];
    for (const piece of pieces) {
      if ("chunk" in piece) {
        out += piece.chunk.text.render();
        base += piece.chunk.text.chars;
        continue;
      }
      unit += Scalars.unit(old.slice(unit), piece.from - scalar);
      const units = Scalars.unit(old.slice(unit), piece.to - piece.from);
      out += old.slice(unit, unit + units);
      unit += units;
      scalar = piece.to;
      olds.push({ from: piece.from, to: piece.to, base });
      base += piece.to - piece.from;
    }
    return [out, olds];
  }

  #text(old: Value): string {
    if (typeof old !== "string")
      throw new EmbeddedInvalidArgumentError("a text field's value is a string");
    return Part.#joined(old, this.#pieces())[0];
  }

  /** A rich text's: its text as a text's, its marks each key's stretches from the chunks read and
   * from the row's marks over the rest, joined where they meet. */
  #marks(old: Value): Value {
    const [held, marks] = Marks.written(old);
    const pieces = this.#pieces();
    const [text, olds] = Part.#joined(held, pieces);
    const keyed = new Map<string, Stretches>();
    const add = (key: string, from: number, to: number, value: Value): void => {
      let stretches = keyed.get(key);
      if (stretches === undefined) keyed.set(key, (stretches = []));
      stretches.push([from, to, value]);
    };
    let base = 0;
    for (const piece of pieces) {
      if (!("chunk" in piece)) {
        base += piece.to - piece.from;
        continue;
      }
      for (const stretch of piece.chunk.marks.stretches)
        if (stretch.len > 0)
          add(
            stretch.key,
            base + stretch.start,
            base + stretch.start + stretch.len,
            this.#fold.named(stretch.id),
          );
      base += piece.chunk.text.chars;
    }
    for (const mark of marks) {
      let [lo, hi] = [0, olds.length];
      while (lo < hi) {
        const mid = (lo + hi) >>> 1;
        if ((olds[mid]?.to ?? 0) > mark.from) hi = mid;
        else lo = mid + 1;
      }
      for (let at = lo; at < olds.length; at++) {
        const part = olds[at];
        if (part === undefined || part.from >= mark.to) break;
        const from = Math.max(mark.from, part.from);
        const to = Math.min(mark.to, part.to);
        if (from < to)
          add(mark.key, from - part.from + part.base, to - part.from + part.base, mark.value);
      }
    }
    return {
      marks: Marks.merged(keyed).map(({ from, key, to, value }) => ({ from, key, to, value })),
      text,
    };
  }

  #list(old: Value): Value[] {
    if (!Array.isArray(old)) throw new EmbeddedInvalidArgumentError("a list's value is an array");
    const out: Value[] = [];
    for (const piece of this.#pieces()) {
      if ("chunk" in piece) {
        for (const item of Fold.listed(this.container.kind, [piece.chunk])) out.push(item);
        continue;
      }
      for (let at = piece.from; at < piece.to; at++) out.push(old[at] ?? unread());
    }
    return out;
  }

  /** A keyed container's own value: each chunk this reader read its entries, every other one the
   * entries of the row's value whose names it holds. */
  #keyed(old: Value): Value {
    const keyeds = new Keyeds(this.container.kind);
    const olds = keyeds.entries(old);
    const shelves = this.#fold.directory.shelves;
    const entries: Slot[] = [];
    let at = 0;
    shelves.forEach((shelf, index) => {
      const next = shelves[index + 1]?.first;
      const read = this.container.slotsAt(shelf.number);
      for (; at < olds.length; at++) {
        const entry = olds[at];
        if (entry === undefined || (next !== undefined && Slots.order(entry.name, next) >= 0))
          break;
        if (read === undefined) entries.push(entry);
      }
      if (read !== undefined) for (const entry of read.entries) entries.push(entry);
    });
    return keyeds.render([new Slots(0, entries)]);
  }

  /** A tree's value: each node a chunk an op reached lost or moved taken out of the row's value
   * with its subtree, each it changed given its value, and each it gained or moved placed again
   * under its parent, among its siblings by key, read through the index. A node whose parent
   * stands nowhere is retracted and renders nowhere. None when a node stands again that the row's
   * value did not hold and a chunk held already: retracted then, its subtree is in chunks no op
   * reached. */
  #tree(old: Value): Value | undefined {
    const root: Branch = { id: "", shown: {}, children: [] };
    const branches = new Map<string, Branch>();
    const parents = new Map<string, Branch>();
    if (!Array.isArray(old)) throw new EmbeddedInvalidArgumentError("a tree's nodes are an array");
    for (const value of old) {
      const fields = Values.object(value);
      const id = fields?._id;
      if (fields === undefined || typeof id !== "string")
        throw new EmbeddedInvalidArgumentError("a tree's node is an object with its _id");
      const named = fields.parent;
      const parent = typeof named === "string" ? branches.get(named) : root;
      if (parent === undefined)
        throw new EmbeddedInvalidArgumentError("a tree's node rendered before its parent");
      const shown: Record<string, Value> = {};
      for (const [key, held] of Object.entries(fields))
        if (held !== undefined && key !== "parent") shown[key] = held;
      const branch: Branch = { id, shown, children: [] };
      branches.set(id, branch);
      parents.set(id, parent);
      parent.children.push(branch);
    }
    const before = new Map<string, Keyed>();
    const after = new Map<string, Keyed>();
    for (const entry of this.#fold.router.entries) {
      if (!this.#fold.holds(entry.inc)) continue;
      const now = this.container.chunk(entry.inc) ?? unread();
      const was = Chunk.decodeList(this.container.bytes(entry.inc), entry.inc);
      for (const [key, item] of List.keyed([was])) before.set(item.id.text, { key, item });
      for (const [key, item] of List.keyed([now])) after.set(item.id.text, { key, item });
    }
    const detach = (id: string): void => {
      const branch = branches.get(id);
      const parent = parents.get(id);
      if (branch === undefined || parent === undefined) return;
      parent.children.splice(parent.children.indexOf(branch), 1);
      parents.delete(id);
    };
    const kind = this.container.kind;
    const declared = kind.kind === "tree" ? kind.item : PLAIN;
    const keyeds = new Keyeds(declared);
    const entries = (item: Item): Value =>
      item.keyed === undefined ? {} : keyeds.render([item.keyed]);
    const shown = (item: Item): Record<string, Value> => {
      const fields = Values.object(Fold.node(item, undefined, declared)) ?? unread();
      const out: Record<string, Value> = {};
      for (const [key, held] of Object.entries(fields)) if (held !== undefined) out[key] = held;
      return out;
    };
    let placing: Keyed[] = [];
    for (const [id, was] of before) {
      const now = after.get(id);
      if (now === undefined || !sameKey(now.key, was.key)) detach(id);
      else if (
        !Values.equal(now.item.value, was.item.value) ||
        !Values.equal(entries(now.item), entries(was.item))
      ) {
        const branch = branches.get(id);
        if (branch !== undefined) branch.shown = shown(now.item);
      }
    }
    for (const [id, now] of after) {
      const was = before.get(id);
      if (was === undefined || !sameKey(now.key, was.key)) placing.push(now);
    }
    const standing = (branch: Branch): boolean => {
      for (let at: Branch | undefined = branch; at !== root; at = parents.get(at.id))
        if (at === undefined) return false;
      return true;
    };
    while (placing.length > 0) {
      const later: Keyed[] = [];
      for (const each of placing) {
        const id = each.item.id.text;
        const parentId = this.#fold.placed(each.item.id)?.node?.parent;
        const parent = parentId === undefined ? root : branches.get(parentId.text);
        if (parent === undefined || !standing(parent)) {
          later.push(each);
          continue;
        }
        let branch = branches.get(id);
        if (branch === undefined) {
          if (before.has(id)) return undefined;
          branch = { id, shown: {}, children: [] };
          branches.set(id, branch);
        }
        branch.shown = shown(each.item);
        this.#hang(parent, branch, each.key, after);
        parents.set(id, parent);
      }
      if (later.length === placing.length) break;
      placing = later;
    }
    const out: Value[] = [];
    const emit = (branch: Branch, parent: Branch): void => {
      out.push(parent === root ? branch.shown : { ...branch.shown, parent: parent.id });
      for (const child of branch.children) emit(child, branch);
    };
    for (const branch of root.children) emit(branch, root);
    return out;
  }

  /** `branch` among `parent`'s children at `key`, its siblings in key order: a sibling's key the
   * chunks an op reached hold, or its index entry's. */
  #hang(parent: Branch, branch: Branch, key: Span, after: ReadonlyMap<string, Keyed>): void {
    const router = this.#fold.router;
    const at = Key.char(key.run, key.off);
    const keyOf = (sibling: Branch): Key => {
      const held = after.get(sibling.id)?.key;
      if (held !== undefined) return Key.char(held.run, held.off);
      const id = ItemId.decode(sibling.id);
      const placed = id === undefined ? undefined : this.#fold.placed(id);
      if (placed === undefined)
        throw new EmbeddedInvariantError("chunked: a tree's node the index does not hold");
      return Key.char(placed.key.run, placed.key.off);
    };
    const siblings = parent.children;
    let [lo, hi] = [0, siblings.length];
    while (lo < hi) {
      const mid = (lo + hi) >>> 1;
      const sibling = siblings[mid];
      if (sibling === undefined) break;
      if (router.cmp(keyOf(sibling), at) > 0) hi = mid;
      else lo = mid + 1;
    }
    siblings.splice(lo, 0, branch);
  }
}
