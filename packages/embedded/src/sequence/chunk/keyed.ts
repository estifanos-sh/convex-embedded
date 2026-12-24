/** {@link Unwritten} {@link Composed} {@link Diff} {@link Keyed} {@link Exact} */
import { CommitTsPlaceholder, type Value } from "convex/values";

import { EmbeddedInvalidArgumentError, EmbeddedInvariantError } from "../../lib/error";
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { decodeKey, encodeKey } from "../key";
import { type Kind, emptyValue, fieldKind } from "../schema";
import { compareStrings, equalValues, pendingValue, valueObject } from "../values";
import { Bits } from "./bits";
import type { Edit } from "./edits";
import type { Op } from "./op";
import { type Slot, Slots } from "./slots";
import type { Exact, Keyed } from "../../../../../docs/spec/fields/conflicts.yaml";
import type { Diff, Composed, Unwritten } from "../../../../../docs/spec/fields/kinds.yaml";
import { point } from "../point";

const unkeyed = (what: string): never => {
  throw new EmbeddedInvariantError(`sequence: a keyed container's ${what}`);
};

export interface Plan {
  readonly heads: readonly Uint8Array[];
  readonly act:
    | { readonly kind: "put"; readonly name: Uint8Array; readonly value: Value }
    | { readonly kind: "sum"; readonly name: Uint8Array; readonly difference: number }
    | { readonly kind: "take"; readonly name: Uint8Array }
    | { readonly kind: "strip"; readonly name: Uint8Array }
    | { readonly kind: "none"; readonly name: Uint8Array };
}

class Entries {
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
    const chunk = point(this.#starts, (start) => start <= at) - 1;
    return this.slots[chunk]?.entries[at - (this.#starts[chunk] ?? 0)];
  }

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

interface Held {
  readonly entries: Entries;
  readonly from: number;
  readonly to: number;
  readonly prefix: number;
}

/** {@link Composed} */
const contained = new Set(["text", "rich", "list", "tree"]);

export class Keyeds {
  constructor(readonly kind: Kind) {}

  static name(this: void, path: readonly string[]): Uint8Array {
    const out = new Bytes();
    for (const key of path) out.str(key);
    return out.finish();
  }

  static member(this: void, set: Uint8Array, value: Value): Uint8Array {
    const key = encodeKey(value);
    const out = new Uint8Array(set.length + key.length);
    out.set(set);
    out.set(key, set.length);
    return out;
  }

  plan(path: readonly string[], edit: Edit): Plan {
    const heads: Uint8Array[] = [];
    let at: Kind | undefined = this.kind;
    for (let depth = 0; depth < path.length; depth++) {
      if (at?.kind !== "map") return unkeyed("path through a key that is not a declared map");
      if (depth > 0) heads.push(Keyeds.name(path.slice(0, depth)));
      at = fieldKind(at, path[depth] ?? "");
    }
    const here = Keyeds.name(path);
    const inner = path.length > 0;
    const kindAt = at?.kind;
    if (kindAt === "value") return unkeyed("plain value declared under a map");
    if (kindAt !== undefined && contained.has(kindAt)) {
      if (edit.kind === "unset" && inner) return { heads, act: { kind: "strip", name: here } };
      if (edit.kind === "reach" && inner) {
        heads.push(here);
        return { heads, act: { kind: "none", name: here } };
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
      return { heads, act: { kind: "none", name: here } };
    }
    return unkeyed("edit its key does not take");
  }

  render(slots: readonly Slots[]): Value {
    let root: Value = emptyValue(this.kind) ?? null;
    for (const chunk of slots)
      for (const slot of chunk.entries)
        if (slot.value !== undefined) root = Keyeds.#place(this.kind, root, slot.name, slot.value);
    return root;
  }

  entries(value: Value): Slot[] {
    const out: Slot[] = [];
    Keyeds.#entries(this.kind, [], value, out, false);
    return out.sort((a, b) => Slots.order(a.name, b.name));
  }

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
        const fields = valueObject(value) ?? unkeyed("map that is not an object");
        for (const [key, held] of Object.entries(fields)) {
          if (held === undefined) continue;
          const inner = fieldKind(kind, key);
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

  /** {@link Exact} */
  static #counted(entry: Value): Value {
    if (typeof entry !== "bigint") return unkeyed("count entry that is not an integer sum");
    return Number(entry);
  }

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
      const inner = fieldKind(kind, key);
      const fields = at;
      if (inner?.kind === "map" || inner?.kind === "set") {
        fields[key] = Keyeds.#place(inner, fields[key] ?? emptyValue(inner) ?? null, rest, value);
        return at;
      }
      if (rest.length > 0) return unkeyed("name past a plain key");
      if (inner !== undefined && contained.has(inner.kind)) {
        fields[key] = emptyValue(inner) ?? null;
        return at;
      }
      fields[key] = inner?.kind === "count" ? Keyeds.#counted(value) : value;
      return at;
    }
    if (kind.kind === "set" && Array.isArray(at)) {
      at.push(decodeKey(name) ?? unkeyed("set member that spells no value"));
      return at;
    }
    if (kind.kind === "count" && name.length === 0) return Keyeds.#counted(value);
    if (kind.kind === "cell" && name.length === 0) return value;
    return unkeyed("entry its kind does not hold");
  }

  /** {@link Diff} */
  diff(slots: readonly Slots[], written: Value): Op[] {
    return this.edits(slots, written).map(([path, edit]) => ({
      kind: "keyed",
      path,
      edit,
      spans: [],
    }));
  }

  edits(slots: readonly Slots[], written: Value): [string[], Edit][] {
    const entries = new Entries(slots);
    const out: [string[], Edit][] = [];
    Keyeds.#at(this.kind, [], { entries, from: 0, to: entries.length, prefix: 0 }, written, out);
    return out;
  }

  static *#live(held: Held): Generator<[number, Slot]> {
    for (let at = held.from; at < held.to; at++) {
      const slot = held.entries.get(at);
      if (slot?.value !== undefined) yield [at, slot];
    }
  }

  static #first(held: Held): [number, Slot] | undefined {
    for (const each of Keyeds.#live(held)) return each;
    return undefined;
  }

  static #own(held: Held): [number, Slot] | undefined {
    const first = Keyeds.#first(held);
    return first?.[1].name.length === held.prefix ? first : undefined;
  }

  static #under(held: Held): Held {
    const own = Keyeds.#own(held);
    return { ...held, from: own === undefined ? held.from : own[0] + 1 };
  }

  static #value(held: Held): Value | undefined {
    const live = Keyeds.#live(held);
    const first = live.next();
    if (first.done === true) return undefined;
    const [, slot] = first.value;
    if (live.next().done !== true || slot.name.length !== held.prefix)
      return unkeyed("name past a plain key");
    return slot.value;
  }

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
    return out.sort((a, b) => compareStrings(a[0], b[0]));
  }

  /** {@link Unwritten} */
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
        if (was === undefined || !equalValues(was, written))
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
      if (pendingValue(member))
        throw new EmbeddedInvalidArgumentError("a set member is never a commit timestamp");
      const key = encodeKey(member);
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
                decodeKey(slot.name.subarray(prefix)) ?? unkeyed("set member that spells no value"),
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

  static #map(
    kind: Kind,
    path: string[],
    base: Held | undefined,
    written: Value,
    out: [string[], Edit][],
  ): void {
    const now = valueObject(written);
    if (now === undefined) throw new EmbeddedInvalidArgumentError("a map's value is an object");
    const was = base === undefined ? [] : Keyeds.#keys(base);
    const keys = Object.keys(now)
      .filter((key) => now[key] !== undefined)
      .sort(compareStrings);
    let [at, next] = [0, 0];
    while (at < was.length || next < keys.length) {
      const held = was[at];
      const key = keys[next];
      const order = held === undefined ? 1 : key === undefined ? -1 : compareStrings(held[0], key);
      const name = order <= 0 ? (held ?? unkeyed("key"))[0] : (key ?? unkeyed("key"));
      const old = order <= 0 ? held?.[1] : undefined;
      const value = order >= 0 ? now[name] : undefined;
      if (order <= 0) at += 1;
      if (order >= 0) next += 1;
      const inner = fieldKind(kind, name);
      path.push(name);
      if (inner !== undefined && value !== undefined) Keyeds.#at(inner, path, old, value, out);
      else if (value !== undefined) {
        const held = old === undefined ? undefined : Keyeds.#value(old);
        if (held === undefined || !equalValues(held, value))
          out.push([[...path], { kind: "assign", value }]);
      } else if (old !== undefined) out.push([[...path], { kind: "unset" }]);
      path.pop();
    }
  }
}
