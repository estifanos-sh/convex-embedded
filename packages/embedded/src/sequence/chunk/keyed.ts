/**
 * Keyed values (build2.md §6: an object, a set and a count keep their representation, the last
 * folded standing and a count a sum of differences): a map's keys, a set's members, a count and a
 * cell, at any depth of declared maps, are the entries of one container ordered by their names, in
 * chunks a directory finds by their first name, so an op reads the entries it names, whatever else
 * the container holds.
 *
 * A name spells a path, `lp(key)` a step, so no name of one key is a prefix of another's; a set's
 * member adds its index key (`../key.ts`), so a set's members follow its own name in Convex's value
 * order. A declared map's or set's own name holds a null while it stands, so one later rows emptied
 * renders empty ({@link Unwritten}); a count's holds its sum, a cell's and a plain key's their
 * value.
 *
 * Folded in commit order ({@link Keyed}): an assign, an unset, an add and a remove each leave what
 * the last committed one wrote, and a count adds its difference to the sum, as Convex's own `n + d`
 * does in commit order, so it is exact while the sum is an integer within 2^53 ({@link Exact}).
 * Every op but an unset reaches the declared maps and the set on its path; an unset takes its name
 * and every name under it.
 *
 * The diff is the object law a list item's set shares (`list.ts`): a plain key assigned when its
 * bytes changed and unset when dropped, a declared key diffed by its kind ({@link Diff}).
 *
 * ```text
 * slots     = uv(n) (uv(shared) lp(rest) value)*   -- in name order, each against the one before
 * directory = uv(n) (u32(chunk) lp(first) u32(version) u32(entries))*
 * change    = uv(steps) lp(key)* edit
 * edit      = 0 value | 1 | 2 zig(difference) | 3 value | 4 value | 5
 *             -- assign, unset, count, add, remove, reach
 * ```
 *
 * `crates/sequence/src/chunk/keyed.rs` is the same.
 */
import { CommitTsPlaceholder, type Value } from "convex/values";

import { EmbeddedInvalidArgumentError, EmbeddedInvariantError } from "../../lib/error";
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { Key } from "../key";
import { type Kind, Schema } from "../schema";
import { Values } from "../values";
import type { Inc } from "./key";
import type { Op } from "./op";
import type { Exact, Keyed } from "../../../../../docs/spec/fields/conflicts.yaml";
import type { Diff, Unwritten } from "../../../../../docs/spec/fields/kinds.yaml";

/** What an op does at its path. */
export type Edit =
  /** A plain key's or a cell's value. */
  | { readonly kind: "assign"; readonly value: Value }
  /** The key and everything under it. */
  | { readonly kind: "unset" }
  /** A count's difference. */
  | { readonly kind: "count"; readonly difference: number }
  | { readonly kind: "add"; readonly value: Value }
  | { readonly kind: "remove"; readonly value: Value }
  /** A declared key written with its kind's empty value where the view had none. */
  | { readonly kind: "reach" };

const TAGS = ["assign", "unset", "count", "add", "remove", "reach"] as const;

export class Edits {
  static write(this: void, out: Bytes, edit: Edit): void {
    out.u32(TAGS.indexOf(edit.kind));
    switch (edit.kind) {
      case "assign":
      case "add":
      case "remove":
        out.value(edit.value);
        break;
      case "count":
        out.i64(edit.difference);
        break;
      case "unset":
      case "reach":
    }
  }

  static read(this: void, reader: Reader): Edit {
    const kind = TAGS[reader.tag(TAGS.length)] ?? "reach";
    switch (kind) {
      case "assign":
      case "add":
      case "remove":
        return { kind, value: reader.value() };
      case "count":
        return { kind, difference: reader.i64() };
      case "unset":
      case "reach":
        return { kind };
    }
  }
}

const order = (left: Uint8Array, right: Uint8Array): number => {
  const length = Math.min(left.length, right.length);
  for (let at = 0; at < length; at++) {
    const a = left[at] ?? 0;
    const b = right[at] ?? 0;
    if (a !== b) return a - b;
  }
  return left.length - right.length;
};

const opens = (name: Uint8Array, prefix: Uint8Array): boolean =>
  name.length >= prefix.length && prefix.every((byte, at) => name[at] === byte);

const spelled = (value: Value): Uint8Array => {
  const out = new Bytes();
  out.value(value);
  return out.finish();
};

const same = (left: Value, right: Value): boolean => order(spelled(left), spelled(right)) === 0;

/** One entry: its name and its value. */
export interface Slot {
  readonly name: Uint8Array;
  value: Value;
}

/** A chunk of a keyed container: its entries in name order. */
export class Slots {
  constructor(
    readonly number: Inc,
    public entries: Slot[] = [],
  ) {}

  #search(name: Uint8Array): [boolean, number] {
    let [lo, hi] = [0, this.entries.length];
    while (lo < hi) {
      const mid = (lo + hi) >>> 1;
      const slot = this.entries[mid];
      if (slot === undefined) break;
      const at = order(slot.name, name);
      if (at === 0) return [true, mid];
      if (at < 0) lo = mid + 1;
      else hi = mid;
    }
    return [false, lo];
  }

  get(name: Uint8Array): Value | undefined {
    const [found, at] = this.#search(name);
    return found ? this.entries[at]?.value : undefined;
  }

  /** `name` holding `value`; answers whether the entries changed. */
  put(name: Uint8Array, value: Value): boolean {
    const [found, at] = this.#search(name);
    const slot = found ? this.entries[at] : undefined;
    if (slot !== undefined) {
      if (same(slot.value, value)) return false;
      slot.value = value;
      return true;
    }
    this.entries.splice(at, 0, { name, value });
    return true;
  }

  /** Every entry whose name `prefix` opens taken out; answers how many. */
  strip(prefix: Uint8Array): number {
    const [, from] = this.#search(prefix);
    let to = from;
    while (to < this.entries.length && opens(this.entries[to]?.name ?? prefix, prefix)) to++;
    this.entries.splice(from, to - from);
    return to - from;
  }

  /** `name` taken out; answers whether it stood. */
  take(name: Uint8Array): boolean {
    const [found, at] = this.#search(name);
    if (found) this.entries.splice(at, 1);
    return found;
  }

  write(out: Bytes): void {
    out.count(this.entries.length);
    let prev: Uint8Array = new Uint8Array();
    for (const slot of this.entries) {
      let shared = 0;
      while (
        shared < prev.length &&
        shared < slot.name.length &&
        prev[shared] === slot.name[shared]
      )
        shared++;
      out.u32(shared);
      out.bytes(slot.name.subarray(shared));
      out.value(slot.value);
      prev = slot.name;
    }
  }

  encode(): Uint8Array {
    const out = new Bytes();
    this.write(out);
    return out.finish();
  }

  clone(): Slots {
    return new Slots(
      this.number,
      this.entries.map((slot) => ({ name: slot.name, value: slot.value })),
    );
  }

  static read(this: void, reader: Reader, number: Inc): Slots {
    const n = reader.count();
    const entries: Slot[] = [];
    let prev: Uint8Array | undefined;
    for (let at = 0; at < n; at++) {
      const shared = reader.u32();
      const rest = reader.bytes();
      const before = prev ?? new Uint8Array();
      if (shared > before.length) reader.refuse("a name sharing no more than the one before");
      const name = new Uint8Array(shared + rest.length);
      name.set(before.subarray(0, shared));
      name.set(rest, shared);
      if (prev !== undefined && order(name, prev) <= 0) reader.refuse("names in order");
      entries.push({ name, value: reader.value() });
      prev = name;
    }
    return new Slots(number, entries);
  }

  static decode(this: void, bytes: Uint8Array, number: Inc): Slots {
    const reader = new Reader(bytes);
    const slots = Slots.read(reader, number);
    reader.finish();
    return slots;
  }
}

/** One chunk as the directory names it: its number, the least name it may hold, the fold that last
 * wrote it and its entries. */
export interface Shelf {
  readonly number: Inc;
  readonly first: Uint8Array;
  version: number;
  entries: number;
}

const unshelved = (): never => {
  throw new EmbeddedInvariantError("sequence: a keyed container's directory holds no chunk");
};

/** A keyed container's directory: its chunks in name order, the first holding every name below the
 * second's first, and each chunk's place in that order by its number. */
export class Directory {
  readonly #ranks = new Map<Inc, number>();

  constructor(readonly shelves: Shelf[] = []) {
    shelves.forEach((shelf, rank) => this.#ranks.set(shelf.number, rank));
  }

  /** An empty container's: one chunk, numbered `number`. */
  static empty(this: void, number: Inc): Directory {
    return new Directory([{ number, first: new Uint8Array(), version: 0, entries: 0 }]);
  }

  /** The chunk that holds `name` if any does. */
  find(name: Uint8Array): Inc {
    let [lo, hi] = [0, this.shelves.length];
    while (lo < hi) {
      const mid = (lo + hi) >>> 1;
      const shelf = this.shelves[mid];
      if (shelf === undefined) break;
      if (order(shelf.first, name) <= 0) lo = mid + 1;
      else hi = mid;
    }
    return (this.shelves[Math.max(lo - 1, 0)] ?? unshelved()).number;
  }

  /** The chunk after `number`, if it holds names `prefix` opens. */
  after(number: Inc, prefix: Uint8Array): Inc | undefined {
    const rank = this.#ranks.get(number);
    const shelf = rank === undefined ? undefined : this.shelves[rank + 1];
    return shelf !== undefined && opens(shelf.first, prefix) ? shelf.number : undefined;
  }

  shelf(number: Inc): Shelf {
    return this.shelves[this.#ranks.get(number) ?? unshelved()] ?? unshelved();
  }

  /** A chunk split after `number`, the new one holding names from `made`'s first. */
  seat(number: Inc, made: Shelf): void {
    const at = (this.#ranks.get(number) ?? unshelved()) + 1;
    this.shelves.splice(at, 0, made);
    for (let rank = at; rank < this.shelves.length; rank++) {
      const shelf = this.shelves[rank];
      if (shelf !== undefined) this.#ranks.set(shelf.number, rank);
    }
  }

  clone(): Directory {
    return new Directory(this.shelves.map((shelf) => ({ ...shelf })));
  }

  write(out: Bytes): void {
    out.count(this.shelves.length);
    for (const shelf of this.shelves) {
      out.u32(shelf.number);
      out.bytes(shelf.first);
      out.u32(shelf.version);
      out.u32(shelf.entries);
    }
  }

  static read(this: void, reader: Reader): Directory {
    const n = reader.count();
    const shelves: Shelf[] = [];
    for (let at = 0; at < n; at++) {
      const number = reader.u32();
      const first = reader.bytes();
      shelves.push({ number, first, version: reader.u32(), entries: reader.u32() });
    }
    return new Directory(shelves);
  }
}

const unkeyed = (what: string): never => {
  throw new EmbeddedInvariantError(`sequence: a keyed container's ${what}`);
};

const unbuilt = (): never => {
  throw new EmbeddedInvariantError(
    "sequence: a text, list or tree inside a keyed container: the chunk core keys none",
  );
};

/** What a fold does at a keyed op's names: put each head where none stands, then its act. */
export interface Plan {
  readonly heads: readonly Uint8Array[];
  readonly act:
    | { readonly kind: "put"; readonly name: Uint8Array; readonly value: Value }
    /** A count's sum moved by its difference. */
    | { readonly kind: "sum"; readonly name: Uint8Array; readonly difference: number }
    | { readonly kind: "take"; readonly name: Uint8Array }
    /** A name and every name under it. */
    | { readonly kind: "strip"; readonly name: Uint8Array }
    | { readonly kind: "none" };
}

/** A declared map's or set's head: it stands while the key does. */
export const HEAD: Value = null;

const keyless = new Set(["text", "rich", "list", "tree", "value"]);

export class Keyeds {
  /** A path's name: `lp(key)` a step. */
  static name(this: void, path: readonly string[]): Uint8Array {
    const out = new Bytes();
    for (const key of path) out.str(key);
    return out.finish();
  }

  /** A set member's name under its set's. */
  static member(this: void, set: Uint8Array, value: Value): Uint8Array {
    const key = Key.of(value);
    const out = new Uint8Array(set.length + key.length);
    out.set(set);
    out.set(key, set.length);
    return out;
  }

  /** The plan of `edit` at `path` in a container of `kind`: the heads of the declared maps above
   * it and of the map or set it reaches, and what it does there. */
  static plan(this: void, kind: Kind, path: readonly string[], edit: Edit): Plan {
    const heads: Uint8Array[] = [];
    let at: Kind | undefined = kind;
    for (let depth = 0; depth < path.length; depth++) {
      if (at?.kind !== "map") return unkeyed("path through a key that is not a declared map");
      if (depth > 0) heads.push(Keyeds.name(path.slice(0, depth)));
      at = Schema.field(at, path[depth] ?? "");
    }
    const here = Keyeds.name(path);
    const inner = path.length > 0;
    const kindAt = at?.kind;
    if (kindAt !== undefined && keyless.has(kindAt)) return unbuilt();
    if (edit.kind === "assign" && (kindAt === undefined || kindAt === "cell"))
      return { heads, act: { kind: "put", name: here, value: edit.value } };
    if (edit.kind === "unset" && inner) return { heads, act: { kind: "strip", name: here } };
    if (kindAt === "count" && edit.kind === "count")
      return { heads, act: { kind: "sum", name: here, difference: edit.difference } };
    if (kindAt === "count" && edit.kind === "reach" && inner)
      return { heads, act: { kind: "sum", name: here, difference: 0 } };
    if (kindAt === "set" && (edit.kind === "add" || edit.kind === "remove")) {
      const name = Keyeds.member(here, edit.value);
      if (inner) heads.push(here);
      return edit.kind === "add"
        ? { heads, act: { kind: "put", name, value: edit.value } }
        : { heads, act: { kind: "take", name } };
    }
    if ((kindAt === "map" || kindAt === "set") && edit.kind === "reach" && inner) {
      heads.push(here);
      return { heads, act: { kind: "none" } };
    }
    return unkeyed("edit its key does not take");
  }

  /** A container of `kind`'s value, from its chunks in directory order: a key, a member or a map
   * no entry reaches is absent, a root its kind's empty value, a cell's null. */
  static render(this: void, kind: Kind, slots: readonly Slots[]): Value {
    let root: Value = Schema.empty(kind) ?? null;
    for (const chunk of slots)
      for (const slot of chunk.entries) root = Keyeds.#place(kind, root, slot.name, slot.value);
    return root;
  }

  /** `at`, a value of `kind`, with the entry `name` holding `value` placed in it. */
  static #place(kind: Kind, at: Value, name: Uint8Array, value: Value): Value {
    if (name.length === 0 && (kind.kind === "map" || kind.kind === "set")) return at;
    if (
      kind.kind === "map" &&
      typeof at === "object" &&
      at !== null &&
      !Array.isArray(at) &&
      !(at instanceof ArrayBuffer) &&
      !(at instanceof CommitTsPlaceholder)
    ) {
      const reader = new Reader(name);
      const key = reader.str();
      const rest = reader.rest;
      const inner = Schema.field(kind, key);
      const fields = at;
      if (inner?.kind === "map" || inner?.kind === "set") {
        fields[key] = Keyeds.#place(inner, fields[key] ?? Schema.empty(inner) ?? null, rest, value);
        return at;
      }
      if (inner !== undefined && keyless.has(inner.kind)) return unbuilt();
      if (rest.length > 0) return unkeyed("name past a plain key");
      fields[key] = value;
      return at;
    }
    if (kind.kind === "set" && Array.isArray(at)) {
      at.push(value);
      return at;
    }
    if ((kind.kind === "count" || kind.kind === "cell") && name.length === 0) return value;
    return unkeyed("entry its kind does not hold");
  }

  /** The ops that take `view` to `written`, a container of `kind`, in key order ({@link Diff}). */
  static diff(this: void, kind: Kind, view: Value, written: Value): Op[] {
    const out: [string[], Edit][] = [];
    Keyeds.changes(kind, [], view, written, out);
    return out.map(([path, edit]) => ({ kind: "keyed", path, edit, spans: [] }));
  }

  /** The edits that take `base` to `written` at `path`, a value of `kind`: a count its difference,
   * a cell its value, a set its removes then its adds by index key, a map each key in key order, a
   * plain one assigned when its bytes changed and unset when dropped, a declared one diffed by its
   * kind and unset when dropped; a declared key the base lacks that its write changes nothing in
   * is reached ({@link Unwritten}). A list item's sets are a map's (`list.ts`). */
  static changes(
    this: void,
    kind: Kind,
    path: string[],
    base: Value | undefined,
    written: Value,
    out: [string[], Edit][],
  ): void {
    const before = out.length;
    switch (kind.kind) {
      case "count": {
        if (typeof written !== "number")
          throw new EmbeddedInvalidArgumentError("a count's value is a number");
        if (base !== undefined && typeof base !== "number") unkeyed("count that is not a number");
        const difference = written - (typeof base === "number" ? base : 0);
        if (!Number.isInteger(difference) || Math.abs(difference) >= 2 ** 53)
          throw new EmbeddedInvalidArgumentError(
            "a count changes by an integer: the written value less the base",
          );
        if (difference !== 0) out.push([[...path], { kind: "count", difference }]);
        break;
      }
      case "cell":
        if (base === undefined || !same(base, written))
          out.push([[...path], { kind: "assign", value: written }]);
        break;
      case "set": {
        if (!Array.isArray(written))
          throw new EmbeddedInvalidArgumentError("a set's value is an array");
        if (base !== undefined && !Array.isArray(base)) unkeyed("set that is not an array");
        const wanted = Keyeds.#keyed(written);
        const had = Keyeds.#keyed(Array.isArray(base) ? base : []);
        const holds = (members: readonly [Uint8Array, Value][], key: Uint8Array): boolean => {
          let [lo, hi] = [0, members.length];
          while (lo < hi) {
            const mid = (lo + hi) >>> 1;
            const at = order((members[mid] ?? unkeyed("member"))[0], key);
            if (at === 0) return true;
            if (at < 0) lo = mid + 1;
            else hi = mid;
          }
          return false;
        };
        for (const [key, value] of had)
          if (!holds(wanted, key)) out.push([[...path], { kind: "remove", value }]);
        for (const [key, value] of wanted)
          if (!holds(had, key)) out.push([[...path], { kind: "add", value }]);
        break;
      }
      case "map": {
        const now = Values.object(written);
        if (now === undefined) throw new EmbeddedInvalidArgumentError("a map's value is an object");
        const was = base === undefined ? undefined : Values.object(base);
        if (base !== undefined && was === undefined) unkeyed("map that is not an object");
        const keys = [...new Set([...Object.keys(was ?? {}), ...Object.keys(now)])].sort(
          Values.compare,
        );
        for (const key of keys) {
          const [old, value] = [was?.[key], now[key]];
          const inner = Schema.field(kind, key);
          path.push(key);
          if (inner !== undefined && value !== undefined)
            Keyeds.changes(inner, path, old, value, out);
          else if (value !== undefined) {
            if (old === undefined || !same(old, value))
              out.push([[...path], { kind: "assign", value }]);
          } else if (old !== undefined) out.push([[...path], { kind: "unset" }]);
          path.pop();
        }
        break;
      }
      case "text":
      case "rich":
      case "list":
      case "tree":
      case "value":
        unbuilt();
    }
    if (base === undefined && out.length === before && path.length > 0)
      out.push([[...path], { kind: "reach" }]);
  }

  /** A set's members by index key, in key order, each once. */
  static #keyed(members: readonly Value[]): [Uint8Array, Value][] {
    const keyed = members.map((member): [Uint8Array, Value] => [Key.of(member), member]);
    keyed.sort((a, b) => order(a[0], b[0]));
    return keyed.filter((each, at) => at === 0 || order((keyed[at - 1] ?? each)[0], each[0]) !== 0);
  }
}
