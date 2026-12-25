/** {@link Composed} {@link Keyed} {@link Exact} */
import { CommitTsPlaceholder, type Value } from "convex/values";

import { EmbeddedInvariantError } from "../../lib/error";
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { decodeKey, encodeKey } from "../key";
import { type Kind, emptyValue, fieldKind } from "../schema";
import { valueObject } from "../values";
import { type Slot, Slots } from "./slots";
import type { Exact, Keyed } from "../../../../../docs/spec/fields/conflicts.yaml";
import type { Composed } from "../../../../../docs/spec/fields/kinds.yaml";

const unkeyed = (what: string): never => {
  throw new EmbeddedInvariantError(`sequence: a keyed container's ${what}`);
};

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
}
