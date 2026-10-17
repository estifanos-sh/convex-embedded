/**
 * Map, set, count and cell (docs/laws/conflicts.md, Keyed slots): a view tree only, one leaf a key
 * or member (the visible digest's grammar: map `0x05 ‖ lp(key) ‖ slot` keyed `lp(key)` in the key's
 * byte order, set `0x06 ‖ lp(memberKey) ‖ val(member)` keyed by the member's index key), replaced
 * on its path, and a count's or cell's root over its one slot. Their records and ops are the same
 * forms and mean the same on any `B`, but a count's: a record carries its difference, an op the
 * count it reaches. `crates/sequence/src/v2/keyed.rs` is the same (its `Map` is `Mapping` here, its
 * `Set` `Members`).
 */
import type { Value } from "convex/values";

import { EmbeddedInvariantError } from "../../lib/error";
import { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import { Digest, Grammar } from "../digest";
import { Key } from "../key";
import { Values } from "../values";
import { type Hashes, type Leaf, Row, View } from "./view";

export const ASSIGN = 0x08;
export const UNSET = 0x09;
export const ADD = 0x0a;
export const REMOVE = 0x0b;
export const COUNT = 0x0c;
export const CELL = 0x0d;
export const CLEAR = 0x0e;

export type KeyedEdit =
  | { readonly kind: "assign"; readonly key: string; readonly value: Value }
  | { readonly kind: "unset"; readonly key: string }
  | { readonly kind: "add"; readonly value: Value }
  | { readonly kind: "remove"; readonly value: Value }
  /** A count's difference in a record; the count it reaches at the head in an op. */
  | { readonly kind: "count"; readonly value: number }
  | { readonly kind: "cell"; readonly value: Value }
  | { readonly kind: "clear" };

export class Keyed {
  static write(this: void, edit: KeyedEdit, out: Bytes): void {
    switch (edit.kind) {
      case "assign":
        out.byte(ASSIGN);
        out.str(edit.key);
        out.value(edit.value);
        return;
      case "unset":
        out.byte(UNSET);
        out.str(edit.key);
        return;
      case "add":
        out.byte(ADD);
        out.value(edit.value);
        return;
      case "remove":
        out.byte(REMOVE);
        out.value(edit.value);
        return;
      case "count":
        out.byte(COUNT);
        out.value(edit.value);
        return;
      case "cell":
        out.byte(CELL);
        out.value(edit.value);
        return;
      case "clear":
        out.byte(CLEAR);
    }
  }

  static read(this: void, tag: number, reader: Reader): KeyedEdit {
    switch (tag) {
      case ASSIGN: {
        const key = reader.str();
        return { kind: "assign", key, value: reader.value() };
      }
      case UNSET:
        return { kind: "unset", key: reader.str() };
      case ADD:
        return { kind: "add", value: reader.value() };
      case REMOVE:
        return { kind: "remove", value: reader.value() };
      case COUNT: {
        const value = reader.value();
        return typeof value === "number" ? { kind: "count", value } : reader.refuse("a count");
      }
      case CELL:
        return { kind: "cell", value: reader.value() };
      default:
        return { kind: "clear" };
    }
  }
}

const encoder = new TextEncoder();
const decoder = new TextDecoder("utf-8", { fatal: true });

/** A map key's leaf name, `lp(key)`. */
const named = (key: string): Uint8Array => new Grammar().lp(encoder.encode(key)).bytes;

/** The key a map leaf's name spells. */
const spelled = (name: Uint8Array): Uint8Array => name.subarray(4);

export const whole = (name: Uint8Array): Uint8Array => name;

/** The key a map leaf's name spells, as a string. */
export const keyOf = (name: Uint8Array): string => decoder.decode(spelled(name));

/**
 * The leaf at the place `name` orders at among `view`'s leaves, by the key each leaf's name spells
 * (`spell`): its index, and whether it is that leaf.
 */
export function find(
  view: View,
  name: Uint8Array,
  spell: (name: Uint8Array) => Uint8Array,
): readonly [number, boolean] {
  const sought = spell(name);
  const at = view.search((key) => Values.bytes(spell(key), sought) < 0);
  const out: Leaf[] = [];
  if (at < view.leaves) view.span(at, at + 1, out);
  const held = out[0];
  return [at, held !== undefined && Values.bytes(spell(held.key), sought) === 0];
}

/**
 * A map: its plain keys' values, and the keys its schema declares nested, whose slots are their
 * containers' roots.
 */
export class Mapping {
  plain = new Map<string, Value>();
  /** Nested keys whose leaf must be rebuilt before a root is read. */
  #stale = new Set<string>();

  constructor(
    public view: View,
    /** Each nested key's kind tag. */
    readonly nested: ReadonlyMap<string, number>,
  ) {}

  /** A map whose schema declares `nested` keys, each with its kind's tag. */
  static of(this: void, container: number, nested: ReadonlyMap<string, number>): Mapping {
    const map = new Mapping(new View(container), nested);
    for (const key of nested.keys()) {
      const name = named(key);
      const [at] = find(map.view, name, spelled);
      map.view.replace(at, at, [new Row(name, 1, new Uint8Array(0), undefined)]);
      map.#stale.add(key);
    }
    return map;
  }

  /** The same map, its view shared until either changes it. */
  clone(): Mapping {
    const out = new Mapping(this.view.clone(), this.nested);
    out.plain = new Map(this.plain);
    out.#stale = new Set(this.#stale);
    return out;
  }

  /** A nested key's container changed: its leaf names the container's root. */
  touch(key: string): void {
    this.#stale.add(key);
  }

  #put(key: string, bytes: Uint8Array, value: Value | undefined): void {
    const name = named(key);
    const [at, held] = find(this.view, name, spelled);
    const data = value === undefined ? undefined : Values.encode(value);
    this.view.replace(at, at + (held ? 1 : 0), [new Row(name, 1, bytes, data)]);
  }

  /** Apply an assignment or an unset of a plain key. */
  apply(edit: KeyedEdit): void {
    if (edit.kind === "assign" && !this.nested.has(edit.key)) {
      this.#put(
        edit.key,
        new Grammar().byte(0x05).lp(encoder.encode(edit.key)).byte(0).value(edit.value).bytes,
        edit.value,
      );
      this.plain.set(edit.key, edit.value);
      return;
    }
    if (edit.kind === "unset" && !this.nested.has(edit.key)) {
      if (this.plain.delete(edit.key)) {
        const [at, held] = find(this.view, named(edit.key), spelled);
        if (held) this.view.replace(at, at + 1, []);
      }
      return;
    }
    throw new EmbeddedInvariantError("sequence: an op a map does not take");
  }

  /**
   * Rebuild the stale nested keys' leaves from their containers' slots (`0x01 ‖ kind ‖ root`), then
   * the map's root, `H(root, 0x05 ‖ tree(L))`.
   */
  root(slots: ReadonlyMap<string, Uint8Array>, hashes: Hashes): Uint8Array {
    for (const key of this.#stale) {
      const bytes = new Grammar().byte(0x05).lp(encoder.encode(key));
      const slot = slots.get(key);
      if (slot !== undefined) bytes.raw(slot);
      this.#put(key, bytes.bytes, undefined);
    }
    this.#stale = new Set();
    return Digest.root(new Grammar().byte(0x05).raw(this.view.digest(hashes)));
  }

  /** The map a persisted view holds: its plain keys' values beside their leaves. */
  static open(this: void, view: View, nested: ReadonlyMap<string, number>): Mapping {
    const map = new Mapping(view, nested);
    for (const held of view.all()) {
      const key = decoder.decode(spelled(held.key));
      if (nested.has(key)) continue;
      if (held.data === undefined)
        throw new EmbeddedInvariantError("sequence: a map leaf with no value");
      map.plain.set(key, Values.decode(held.data));
    }
    return map;
  }

  /** The nested keys whose leaves a root must rebuild. */
  stale(): string[] {
    return [...this.#stale];
  }
}

/**
 * A set: its members' leaves by their index key, in Convex's value order, each member kept beside
 * its leaf's bytes, so the view is the set and a clone of it costs a count.
 */
export class Members {
  constructor(public view: View) {}

  /** The same set, its view shared until either changes it. */
  clone(): Members {
    return new Members(this.view.clone());
  }

  /** The members in order. */
  members(): Value[] {
    return this.view.all().map((leaf) => {
      if (leaf.data === undefined)
        throw new EmbeddedInvariantError("sequence: a set leaf with no member");
      const reader = new Reader(leaf.data);
      const value = reader.value();
      reader.finish();
      return value;
    });
  }

  /** Apply an add or a remove. */
  apply(edit: KeyedEdit): void {
    if (edit.kind === "add") {
      const key = Key.of(edit.value);
      const [at, held] = find(this.view, key, whole);
      const bytes = new Grammar().byte(0x06).lp(key).value(edit.value).bytes;
      this.view.replace(at, at + (held ? 1 : 0), [
        new Row(key, 1, bytes, Values.encode(edit.value)),
      ]);
      return;
    }
    if (edit.kind === "remove") {
      const [at, held] = find(this.view, Key.of(edit.value), whole);
      if (held) this.view.replace(at, at + 1, []);
      return;
    }
    throw new EmbeddedInvariantError("sequence: an op a set does not take");
  }

  /** `H(root, 0x06 ‖ tree(L))`. */
  root(hashes: Hashes): Uint8Array {
    return Digest.root(new Grammar().byte(0x06).raw(this.view.digest(hashes)));
  }
}
