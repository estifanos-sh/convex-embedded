/**
 * Keyed values (build2.md §6: an object, a set and a count keep their representation, the last
 * folded standing and a count a sum of differences): a map's keys, a set's members, a count and a
 * cell, at any depth of declared maps, are the entries of one container ordered by their names, in
 * chunks a directory finds by the least name each may hold, the shortest that parts it from the
 * chunk below (`Slots.least`), so an op reads the entries it names, whatever else the container
 * holds.
 *
 * A name spells a path, `lp(key)` a step, so no name of one key is a prefix of another's; a set's
 * member adds its index key (`../key.ts`), so a set's members follow its own name in Convex's value
 * order, and a member's entry holds a null: the member is the value its index key spells. A
 * declared map's or set's own name holds a null while it stands, so one later rows emptied renders
 * empty ({@link Unwritten}); a count's holds its integer sum, a cell's and a plain key's their
 * value.
 *
 * Folded in commit order ({@link Keyed}): an assign, an unset, an add and a remove each leave what
 * the last committed one wrote, and a count adds its difference to an integer sum, made a float once
 * when rendered, so it is exact whatever the order of its differences, each within 2^53 - 1 of zero
 * ({@link Exact}). Every op reaches the declared maps above its key, and an add, a remove or a
 * reach the set or map it names; an unset takes its name and every name under it.
 *
 * A text, rich text, list or tree a declared map holds is a container of its own ({@link Composed}):
 * its key's entry holds a null while a write reached it, as a declared map's does, and its content
 * folds and diffs in its own container.
 *
 * The diff is the object law a list item's set shares (`list.ts`): a plain key assigned when its
 * bytes changed and unset when dropped, a declared key diffed by its kind ({@link Diff}).
 *
 * A container's chunks are `slots.ts`, its directory `shelves.ts` and an op's edit `edits.ts`; a
 * change is `uv(steps) lp(key)* edit`.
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
import { Bits } from "./bits";
import type { Edit } from "./edits";
import type { Op } from "./op";
import { type Slot, Slots } from "./slots";
import type { Exact, Keyed } from "../../../../../docs/spec/fields/conflicts.yaml";
import type { Diff, Composed, Unwritten } from "../../../../../docs/spec/fields/kinds.yaml";

const unkeyed = (what: string): never => {
  throw new EmbeddedInvariantError(`sequence: a keyed container's ${what}`);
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

/** A container's entries in name order across its chunks, live and dead, numbered from the
 * first. */
class Entries {
  /** The entries before each chunk. */
  readonly #starts: number[] = [];

  constructor(readonly slots: readonly Slots[]) {
    let total = 0;
    for (const chunk of slots) {
      this.#starts.push(total);
      total += chunk.entries.length;
    }
    this.#starts.push(total);
  }

  get length(): number {
    return this.#starts[this.#starts.length - 1] ?? 0;
  }

  get(at: number): Slot | undefined {
    const chunk =
      Entries.#partition(0, this.#starts.length, (index) => (this.#starts[index] ?? 0) <= at) - 1;
    return this.slots[chunk]?.entries[at - (this.#starts[chunk] ?? 0)];
  }

  /** The first of `lo..hi` at which `low` no longer holds, `low` holding for a prefix of them. */
  partition(lo: number, hi: number, low: (slot: Slot) => boolean): number {
    return Entries.#partition(lo, hi, (at) => {
      const slot = this.get(at);
      return slot !== undefined && low(slot);
    });
  }

  static #partition(lo: number, hi: number, low: (at: number) => boolean): number {
    while (lo < hi) {
      const mid = (lo + hi) >>> 1;
      if (low(mid)) lo = mid + 1;
      else hi = mid;
    }
    return lo;
  }
}

/** The entries under one name, in name order: every entry of `from..to`, which its first `prefix`
 * bytes open; a dead one is passed over. */
interface Held {
  readonly entries: Entries;
  readonly from: number;
  readonly to: number;
  readonly prefix: number;
}

/** The kinds a map holds as containers of their own, its entry only their key's presence
 * ({@link Composed}). */
const contained = new Set(["text", "rich", "list", "tree"]);

/** A keyed container of `kind`: its ops' plans, its render and its diff. */
export class Keyeds {
  constructor(readonly kind: Kind) {}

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
  plan(path: readonly string[], edit: Edit): Plan {
    const heads: Uint8Array[] = [];
    let at: Kind | undefined = this.kind;
    for (let depth = 0; depth < path.length; depth++) {
      if (at?.kind !== "map") return unkeyed("path through a key that is not a declared map");
      if (depth > 0) heads.push(Keyeds.name(path.slice(0, depth)));
      at = Schema.field(at, path[depth] ?? "");
    }
    const here = Keyeds.name(path);
    const inner = path.length > 0;
    const kindAt = at?.kind;
    if (kindAt === "value") return unkeyed("plain value declared under a map");
    if (kindAt !== undefined && contained.has(kindAt)) {
      if (edit.kind === "unset" && inner) return { heads, act: { kind: "strip", name: here } };
      if (edit.kind === "reach" && inner) {
        heads.push(here);
        return { heads, act: { kind: "none" } };
      }
      return unkeyed("edit a nested container's key does not take");
    }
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
        ? { heads, act: { kind: "put", name, value: null } }
        : { heads, act: { kind: "take", name } };
    }
    if ((kindAt === "map" || kindAt === "set") && edit.kind === "reach" && inner) {
      heads.push(here);
      return { heads, act: { kind: "none" } };
    }
    return unkeyed("edit its key does not take");
  }

  /** A container of `kind`'s value, from its chunks in directory order: a key, a member or a map
   * no entry reaches is absent, a root its kind's empty value, a cell's null, and a nested
   * container's key its kind's empty value while its entry stands, which the field's render
   * replaces with the container's own (`fold.ts`). */
  render(slots: readonly Slots[]): Value {
    let root: Value = Schema.empty(this.kind) ?? null;
    for (const chunk of slots)
      for (const slot of chunk.entries)
        if (slot.value !== undefined) root = Keyeds.#place(this.kind, root, slot.name, slot.value);
    return root;
  }

  /** The entries whose {@link render} is `value`, in name order: a declared map's or set's own
   * name holding a null below the root, a set's members, a count's sum, a cell's and a plain key's
   * value. A nested container's key holds its presence alone, which no value spells, so it holds
   * none here. */
  entries(value: Value): Slot[] {
    const out: Slot[] = [];
    Keyeds.#entries(this.kind, [], value, out, false);
    return out.sort((a, b) => Slots.order(a.name, b.name));
  }

  /** The {@link entries} a write's base `value` stands for, each nested container's key its null
   * head where `value` holds the key, so a {@link diff} against them reads that key as present. */
  held(value: Value): Slots[] {
    const out: Slot[] = [];
    Keyeds.#entries(this.kind, [], value, out, true);
    return [
      new Slots(
        0,
        out.sort((a, b) => Slots.order(a.name, b.name)),
      ),
    ];
  }

  static #entries(kind: Kind, path: string[], value: Value, out: Slot[], heads: boolean): void {
    const name = Keyeds.name(path);
    switch (kind.kind) {
      case "map": {
        if (path.length > 0) out.push({ name, value: null });
        const fields = Values.object(value) ?? unkeyed("map that is not an object");
        for (const [key, held] of Object.entries(fields)) {
          if (held === undefined) continue;
          const inner = Schema.field(kind, key);
          path.push(key);
          if (inner === undefined) out.push({ name: Keyeds.name(path), value: held });
          else if (!contained.has(inner.kind)) Keyeds.#entries(inner, path, held, out, heads);
          else if (heads) out.push({ name: Keyeds.name(path), value: null });
          path.pop();
        }
        return;
      }
      case "set": {
        if (path.length > 0) out.push({ name, value: null });
        if (!Array.isArray(value)) return unkeyed("set that is not an array");
        for (const member of value) out.push({ name: Keyeds.member(name, member), value: null });
        return;
      }
      case "count":
        if (typeof value !== "number" || !Number.isInteger(value))
          return unkeyed("count that is not an integer");
        out.push({ name, value: BigInt(value) });
        return;
      case "cell":
        out.push({ name, value });
        return;
      case "text":
      case "rich":
      case "list":
      case "tree":
      case "value":
        return unkeyed("entry its kind does not hold");
    }
  }

  /** A count's entry as the container renders it: the exact integer sum, made a float once
   * ({@link Exact}). */
  static #counted(entry: Value): Value {
    if (typeof entry !== "bigint") return unkeyed("count entry that is not an integer sum");
    return Number(entry);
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
      if (rest.length > 0) return unkeyed("name past a plain key");
      if (inner !== undefined && contained.has(inner.kind)) {
        fields[key] = Schema.empty(inner) ?? null;
        return at;
      }
      fields[key] = inner?.kind === "count" ? Keyeds.#counted(value) : value;
      return at;
    }
    if (kind.kind === "set" && Array.isArray(at)) {
      at.push(Key.decode(name) ?? unkeyed("set member that spells no value"));
      return at;
    }
    if (kind.kind === "count" && name.length === 0) return Keyeds.#counted(value);
    if (kind.kind === "cell" && name.length === 0) return value;
    return unkeyed("entry its kind does not hold");
  }

  /** The ops that take the container, its entries as `slots` holds them in directory order, to
   * `written`, in key order ({@link Diff}). The entries are read where they stand: no value is
   * rendered or spelled to compare, so a write costs the keys it walks and the edits it authors. */
  diff(slots: readonly Slots[], written: Value): Op[] {
    return this.edits(slots, written).map(([path, edit]) => ({
      kind: "keyed",
      path,
      edit,
      spans: [],
    }));
  }

  /** {@link diff}'s edits, each with its path: an object item's declared keys take them as ops
   * naming the item (`list.ts`, `List.nested`). */
  edits(slots: readonly Slots[], written: Value): [string[], Edit][] {
    const entries = new Entries(slots);
    const out: [string[], Edit][] = [];
    Keyeds.#at(this.kind, [], { entries, from: 0, to: entries.length, prefix: 0 }, written, out);
    return out;
  }

  /** Its live entries, each with its number. */
  static *#live(held: Held): Generator<[number, Slot]> {
    for (let at = held.from; at < held.to; at++) {
      const slot = held.entries.get(at);
      if (slot?.value !== undefined) yield [at, slot];
    }
  }

  /** The first live entry and its number. */
  static #first(held: Held): [number, Slot] | undefined {
    for (const each of Keyeds.#live(held)) return each;
    return undefined;
  }

  /** The entry named the prefix itself: a declared map's or set's head, a count's sum, a cell's
   * or a plain key's value. */
  static #own(held: Held): [number, Slot] | undefined {
    const first = Keyeds.#first(held);
    return first?.[1].name.length === held.prefix ? first : undefined;
  }

  /** The entries past the own one: a map's keys, a set's members. */
  static #under(held: Held): Held {
    const own = Keyeds.#own(held);
    return { ...held, from: own === undefined ? held.from : own[0] + 1 };
  }

  /** A plain key's, a cell's or a count's entry, none where the root holds none. */
  static #value(held: Held): Value | undefined {
    const live = Keyeds.#live(held);
    const first = live.next();
    if (first.done === true) return undefined;
    const [, slot] = first.value;
    if (live.next().done !== true || slot.name.length !== held.prefix)
      return unkeyed("name past a plain key");
    return slot.value;
  }

  /** A map's keys in UTF-8 order, each with the entries under it, which stand
   * together since no key's name is a prefix of another's. */
  static #keys(held: Held): [string, Held][] {
    const out: [string, Held][] = [];
    const under = Keyeds.#under(held);
    let at = under.from;
    for (let first = Keyeds.#first({ ...under, from: at }); first !== undefined;) {
      const [from, slot] = first;
      const reader = new Reader(slot.name.subarray(held.prefix));
      const key = reader.str();
      const prefix = slot.name.length - reader.rest.length;
      const named = slot.name.subarray(0, prefix);
      const to = held.entries.partition(from, under.to, (each) => Slots.opens(each.name, named));
      out.push([key, { entries: held.entries, from, to, prefix }]);
      at = to;
      first = Keyeds.#first({ ...under, from: at });
    }
    return out.sort((a, b) => Values.compare(a[0], b[0]));
  }

  /** The edits that take `base` to `written` at `path`, a value of `kind`: a count its difference,
   * a cell its value, a set its removes then its adds by index key, a map each key in key order, a
   * plain one assigned when its bytes changed and unset when dropped, a declared one diffed by its
   * kind and unset when dropped; a declared key the base lacks that its write changes nothing in
   * is reached ({@link Unwritten}). */
  static #at(
    kind: Kind,
    path: string[],
    base: Held | undefined,
    written: Value,
    out: [string[], Edit][],
  ): void {
    const before = out.length;
    switch (kind.kind) {
      case "count": {
        if (typeof written !== "number")
          throw new EmbeddedInvalidArgumentError("a count's value is a number");
        const sum = base === undefined ? undefined : Keyeds.#value(base);
        if (sum !== undefined && typeof sum !== "bigint")
          unkeyed("count entry that is not an integer sum");
        const difference = written - (typeof sum === "bigint" ? Number(sum) : 0);
        if (!Number.isInteger(difference) || Math.abs(difference) >= 2 ** 53)
          throw new EmbeddedInvalidArgumentError(
            "a count changes by an integer: the written value less the base",
          );
        if (difference !== 0) out.push([[...path], { kind: "count", difference }]);
        break;
      }
      case "cell": {
        const held = base === undefined ? undefined : Keyeds.#value(base);
        const was = held === undefined && path.length === 0 ? null : held;
        if (was === undefined || !Values.equal(was, written))
          out.push([[...path], { kind: "assign", value: written }]);
        break;
      }
      case "set":
        Keyeds.#set(path, base, written, out);
        break;
      case "map":
        Keyeds.#map(kind, path, base, written, out);
        break;
      case "text":
      case "rich":
      case "list":
      case "tree":
        break;
      case "value":
        unkeyed("plain value declared under a map");
    }
    if (base === undefined && out.length === before && path.length > 0)
      out.push([[...path], { kind: "reach" }]);
  }

  /** A set's members against the entries under its name, each written member's index key spelled
   * once and found among them. */
  static #set(
    path: string[],
    base: Held | undefined,
    written: Value,
    out: [string[], Edit][],
  ): void {
    if (!Array.isArray(written))
      throw new EmbeddedInvalidArgumentError("a set's value is an array");
    const held = base === undefined ? undefined : Keyeds.#under(base);
    const [from, to, prefix] = held === undefined ? [0, 0, 0] : [held.from, held.to, held.prefix];
    const kept = new Bits(to - from);
    const added: [Uint8Array, Value][] = [];
    for (const member of written) {
      if (Values.pending(member))
        throw new EmbeddedInvalidArgumentError("a set member is never a commit timestamp");
      const key = Key.of(member);
      const at =
        held === undefined
          ? from
          : held.entries.partition(
              from,
              to,
              (slot) => Slots.order(slot.name.subarray(prefix), key) < 0,
            );
      const slot = at < to ? held?.entries.get(at) : undefined;
      if (slot?.value !== undefined && Slots.order(slot.name.subarray(prefix), key) === 0)
        kept.set(at - from);
      else added.push([key, member]);
    }
    if (held !== undefined)
      for (const [at, slot] of Keyeds.#live(held))
        if (!kept.get(at - from))
          out.push([
            [...path],
            {
              kind: "remove",
              value:
                Key.decode(slot.name.subarray(prefix)) ??
                unkeyed("set member that spells no value"),
            },
          ]);
    added.sort((a, b) => Slots.order(a[0], b[0]));
    let last: Uint8Array | undefined;
    for (const [key, value] of added) {
      if (last === undefined || Slots.order(last, key) !== 0)
        out.push([[...path], { kind: "add", value }]);
      last = key;
    }
  }

  /** A map's held keys and written keys, joined in key order. */
  static #map(
    kind: Kind,
    path: string[],
    base: Held | undefined,
    written: Value,
    out: [string[], Edit][],
  ): void {
    const now = Values.object(written);
    if (now === undefined) throw new EmbeddedInvalidArgumentError("a map's value is an object");
    const was = base === undefined ? [] : Keyeds.#keys(base);
    const keys = Object.keys(now)
      .filter((key) => now[key] !== undefined)
      .sort(Values.compare);
    let [at, next] = [0, 0];
    while (at < was.length || next < keys.length) {
      const held = was[at];
      const key = keys[next];
      const order = held === undefined ? 1 : key === undefined ? -1 : Values.compare(held[0], key);
      const name = order <= 0 ? (held ?? unkeyed("key"))[0] : (key ?? unkeyed("key"));
      const old = order <= 0 ? held?.[1] : undefined;
      const value = order >= 0 ? now[name] : undefined;
      if (order <= 0) at += 1;
      if (order >= 0) next += 1;
      const inner = Schema.field(kind, name);
      path.push(name);
      if (inner !== undefined && value !== undefined) Keyeds.#at(inner, path, old, value, out);
      else if (value !== undefined) {
        const held = old === undefined ? undefined : Keyeds.#value(old);
        if (held === undefined || !Values.equal(held, value))
          out.push([[...path], { kind: "assign", value }]);
      } else if (old !== undefined) out.push([[...path], { kind: "unset" }]);
      path.pop();
    }
  }
}
