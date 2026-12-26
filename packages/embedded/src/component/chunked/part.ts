/** {@link Named} */
import type { Value } from "convex/values";

import { EmbeddedInvalidArgumentError, EmbeddedInvariantError } from "../../lib/error";
import { Chunk } from "../../sequence/chunk/codec";
import { type Address, Fold, type View } from "../../sequence/chunk/fold";
import { type Item, ItemId } from "../../sequence/chunk/items";
import { type Inc, Key, sameRun } from "../../sequence/chunk/key";
import { Keyeds } from "../../sequence/chunk/keyed";
import { PLAIN, keyedSpans } from "../../sequence/chunk/list";
import type { KeyMaps } from "../../sequence/chunk/keymaps";
import { Marks, type Stretches } from "../../sequence/chunk/marks";
import type { Router } from "../../sequence/chunk/router";
import { type Slot, Slots } from "../../sequence/chunk/slots";
import { type Span } from "../../sequence/chunk/text";
import { scalarUnit } from "../../sequence/chunk/scalars";
import { equalValues, valueObject } from "../../sequence/values";
import type { Container } from "./container";
import { Draft, type Folded, type Stood } from "./draft";
import type { Composed } from "../../../../../docs/spec/fields/kinds.yaml";
import type { Named } from "../../../../../docs/spec/fields/log.yaml";
import type { Retracted } from "../../../../../docs/spec/fields/conflicts.yaml";

type Piece = { readonly chunk: Chunk } | { readonly from: number; readonly to: number };

interface Branch {
  readonly id: string;
  shown: Record<string, Value>;
  children: Branch[];
}

interface Keyed {
  readonly key: Span;
  readonly item: Item;
}

const unread = (): never => {
  throw new EmbeddedInvariantError("chunked: a chunk neither read nor in the row's value");
};

const sameKey = (a: Span, b: Span): boolean => a.off === b.off && sameRun(a.run, b.run);

/** {@link Composed} */
export type Status = "unwritten" | "laid" | "stored";

export class Part {
  #draft: Draft;
  readonly #before: Router;

  constructor(
    readonly address: Address,
    readonly container: Container,
    readonly maps: KeyMaps,
    public status: Status = "stored",
  ) {
    this.#before = container.router.clone();
    this.#draft = this.#open();
  }

  get draft(): Draft {
    return this.#draft;
  }

  #open(): Draft {
    const container = this.container;
    return new Draft(
      container.kind,
      container.router.clone(),
      this.maps,
      container.reader,
      container.index.clone(),
      container.directory.clone(),
      container.valued.clone(),
    );
  }

  /** {@link Paged} */
  stand(documents: readonly Stood[], same: boolean): void {
    const { finished } = this.#draft;
    if (same && finished !== undefined)
      this.container.show(finished.chunks, finished.ids, finished.slots, finished.applied.written);
    else
      for (const { number, payload, bytes } of documents)
        this.container.stand(number, payload, bytes);
  }

  get view(): View {
    return this.#draft.view();
  }

  /** {@link Paged} */
  finish(): Folded {
    const { finished, untouched } = this.#draft;
    if (finished === undefined && !untouched)
      throw new EmbeddedInvariantError("chunked: a container's records with no finish");
    const folded = finished ?? this.#draft.unmoved;
    this.container.wrote(
      folded.chunks,
      folded.ids,
      folded.slots,
      folded.router,
      folded.index ?? this.container.index,
      folded.directory ?? this.container.directory,
      folded.encoded,
      folded.applied.written,
      folded.valued,
      folded.applied.dropped,
    );
    /** {@link Composed} */
    for (const map of folded.maps) this.maps.insert(map);
    this.#draft = this.#open();
    return folded;
  }

  /** {@link Named} */
  spliced(old: Value): Value {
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

  #pieces(): Piece[] {
    const at = new Map<Inc, readonly [number, number]>();
    let offset = 0;
    for (const entry of this.#before.entries) {
      at.set(entry.inc, [offset, offset + entry.chars]);
      offset += entry.chars;
    }
    return this.#draft.router.entries.map((entry): Piece => {
      const chunk = this.container.chunk(entry.inc);
      if (chunk !== undefined) return { chunk };
      const [from, to] = at.get(entry.inc) ?? unread();
      return { from, to };
    });
  }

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
      unit += scalarUnit(old.slice(unit), piece.from - scalar);
      const units = scalarUnit(old.slice(unit), piece.to - piece.from);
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
            this.#draft.named(stretch.id),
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
        for (const item of new Fold(this.container.kind).listed([piece.chunk])) out.push(item);
        continue;
      }
      for (let at = piece.from; at < piece.to; at++) out.push(old[at] ?? unread());
    }
    return out;
  }

  #keyed(old: Value): Value {
    const keyeds = new Keyeds(this.container.kind);
    const olds = keyeds.entries(old);
    const shelves = this.#draft.directory.shelves;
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

  /** {@link Retracted} */
  #tree(old: Value): Value {
    const root: Branch = { id: "", shown: {}, children: [] };
    const branches = new Map<string, Branch>();
    const parents = new Map<string, Branch>();
    if (!Array.isArray(old)) throw new EmbeddedInvalidArgumentError("a tree's nodes are an array");
    for (const value of old) {
      const fields = valueObject(value);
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
    for (const entry of this.#draft.router.entries) {
      if (!this.#draft.holds(entry.inc)) continue;
      const now = this.container.chunk(entry.inc) ?? unread();
      const was = Chunk.decodeList(this.container.bytes(entry.inc), entry.inc);
      for (const [key, item] of keyedSpans([was])) before.set(item.id.text, { key, item });
      for (const [key, item] of keyedSpans([now])) after.set(item.id.text, { key, item });
    }
    const thinned = new Set<Branch>();
    const detach = (id: string): void => {
      const parent = parents.get(id);
      if (parent === undefined) return;
      thinned.add(parent);
      parents.delete(id);
    };
    const kind = this.container.kind;
    const declared = kind.kind === "tree" ? kind.item : PLAIN;
    const keyeds = new Keyeds(declared);
    const entries = (item: Item): Value =>
      item.keyed === undefined ? {} : keyeds.render([item.keyed]);
    const shown = (item: Item): Record<string, Value> => {
      const fields = valueObject(new Fold(declared).node(item, undefined)) ?? unread();
      const out: Record<string, Value> = {};
      for (const [key, held] of Object.entries(fields)) if (held !== undefined) out[key] = held;
      return out;
    };
    let placing: Keyed[] = [];
    for (const [id, was] of before) {
      const now = after.get(id);
      if (now === undefined || !sameKey(now.key, was.key)) detach(id);
      else if (
        !equalValues(now.item.value, was.item.value) ||
        !equalValues(entries(now.item), entries(was.item))
      ) {
        const branch = branches.get(id);
        if (branch !== undefined) branch.shown = shown(now.item);
      }
    }
    for (const parent of thinned)
      parent.children = parent.children.filter((child) => parents.has(child.id));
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
        const parentId = this.#draft.placed(each.item.id)?.node?.parent;
        const parent = parentId === undefined ? root : branches.get(parentId.text);
        if (parent === undefined || !standing(parent)) {
          later.push(each);
          continue;
        }
        let branch = branches.get(id);
        if (branch === undefined) {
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

  #hang(parent: Branch, branch: Branch, key: Span, after: ReadonlyMap<string, Keyed>): void {
    const router = this.#draft.router;
    const at = Key.char(key.run, key.off);
    const keyOf = (sibling: Branch): Key => {
      const held = after.get(sibling.id)?.key;
      if (held !== undefined) return Key.char(held.run, held.off);
      const id = ItemId.decode(sibling.id);
      const placed = id === undefined ? undefined : this.#draft.placed(id);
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
