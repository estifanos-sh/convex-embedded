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
 * renders empty ({@link Unwritten}); a count's holds its integer sum, a cell's and a plain key's their
 * value.
 *
 * Folded in commit order ({@link Keyed}): an assign, an unset, an add and a remove each leave what
 * the last committed one wrote, and a count adds its difference to an integer sum, made a float once
 * when rendered, so it is exact whatever the order of its differences, each within 2^53 - 1 of zero
 * ({@link Exact}). Every op reaches the declared maps above its key, and an add, a remove or a
 * reach the set or map it names; an unset takes its name and every name under it.
 *
 * A text, rich text, list or tree a declared map holds is a container of its own ({@link Nesting}):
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
import type { Edit } from "./edits";
import type { Op } from "./op";
import { type Slot, Slots } from "./slots";
import type { Exact, Keyed } from "../../../../../docs/spec/fields/conflicts.yaml";
import type { Diff, Nesting, Unwritten } from "../../../../../docs/spec/fields/kinds.yaml";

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

/** The kinds a map holds as containers of their own, its entry only their key's presence
 * ({@link Nesting}). */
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
   * no entry reaches is absent, a root its kind's empty value, a cell's null, and a nested
   * container's key its kind's empty value while its entry stands, which the field's render
   * replaces with the container's own (`fold.ts`). */
  render(slots: readonly Slots[]): Value {
    let root: Value = Schema.empty(this.kind) ?? null;
    for (const chunk of slots)
      for (const slot of chunk.entries)
        root = Keyeds.#place(this.kind, root, slot.name, slot.value);
    return root;
  }

  /** The entries whose {@link render} is `value`, in name order: a declared map's or set's own
   * name holding a null below the root, a set's members, a count's sum, a cell's and a plain key's
   * value. A nested container's key holds its presence alone, which no value spells, so it holds
   * none here. */
  entries(value: Value): Slot[] {
    const out: Slot[] = [];
    Keyeds.#entries(this.kind, [], value, out);
    return out.sort((a, b) => Slots.order(a.name, b.name));
  }

  static #entries(kind: Kind, path: string[], value: Value, out: Slot[]): void {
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
          else if (!contained.has(inner.kind)) Keyeds.#entries(inner, path, held, out);
          path.pop();
        }
        return;
      }
      case "set": {
        if (path.length > 0) out.push({ name, value: null });
        if (!Array.isArray(value)) return unkeyed("set that is not an array");
        for (const member of value) out.push({ name: Keyeds.member(name, member), value: member });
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
      at.push(value);
      return at;
    }
    if (kind.kind === "count" && name.length === 0) return Keyeds.#counted(value);
    if (kind.kind === "cell" && name.length === 0) return value;
    return unkeyed("entry its kind does not hold");
  }

  /** The ops that take `view` to `written`, a container of `kind`, in key order ({@link Diff}). */
  diff(view: Value, written: Value): Op[] {
    const out: [string[], Edit][] = [];
    Keyeds.#changes(this.kind, [], view, written, out);
    return out.map(([path, edit]) => ({ kind: "keyed", path, edit, spans: [] }));
  }

  /** The edits that take `base` to `written` at `path`, a value of `kind`: a count its difference,
   * a cell its value, a set its removes then its adds by index key, a map each key in key order, a
   * plain one assigned when its bytes changed and unset when dropped, a declared one diffed by its
   * kind and unset when dropped; a declared key the base lacks that its write changes nothing in
   * is reached ({@link Unwritten}). A list item's sets are a map's (`list.ts`). */
  changes(path: string[], base: Value | undefined, written: Value, out: [string[], Edit][]): void {
    Keyeds.#changes(this.kind, path, base, written, out);
  }

  static #changes(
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
        if (base === undefined || !Slots.same(base, written))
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
            const at = Slots.order((members[mid] ?? unkeyed("member"))[0], key);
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
            Keyeds.#changes(inner, path, old, value, out);
          else if (value !== undefined) {
            if (old === undefined || !Slots.same(old, value))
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
        break;
      case "value":
        unkeyed("plain value declared under a map");
    }
    if (base === undefined && out.length === before && path.length > 0)
      out.push([[...path], { kind: "reach" }]);
  }

  /** A set's members by index key, in key order, each once. */
  static #keyed(members: readonly Value[]): [Uint8Array, Value][] {
    const keyed = members.map((member): [Uint8Array, Value] => [Key.of(member), member]);
    keyed.sort((a, b) => Slots.order(a[0], b[0]));
    return keyed.filter(
      (each, at) => at === 0 || Slots.order((keyed[at - 1] ?? each)[0], each[0]) !== 0,
    );
  }
}
