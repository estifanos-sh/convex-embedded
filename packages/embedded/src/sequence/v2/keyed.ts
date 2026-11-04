/**
 * Map, set, count and cell ({@link Keyed}): a view tree only, one leaf a key
 * or member (the visible digest's grammar: map `0x05 ‖ lp(key) ‖ slot` keyed `lp(key)` in the key's
 * byte order, set `0x06 ‖ lp(memberKey) ‖ val(member)` keyed by the member's index key), replaced
 * on its path, and a count's or cell's root over its one slot. Their records and ops are the same
 * forms and mean the same on any `B`: a count's carries its difference. A slot a fold set (a pending
 * record folded at a seq past `FOLD`) is claimed by that seq, kept in its leaf's data, never its
 * bytes, and an entry leaves a claimed slot as the fold set it.
 * `crates/sequence/src/v2/keyed.rs` is the same (its `Map` is `Mapping` here, its `Set` `Members`).
 */
import type { Value } from "convex/values";

import { EmbeddedInvariantError } from "../../lib/error";
import { Reader } from "../../lib/reader";
import { Digest, Grammar } from "../digest";
import { Key } from "../key";
import { Values } from "../values";
import type { KeyedEdit } from "./ops";
import { type Hashes, type Leaf, Row, View } from "./view";
import type { Keyed } from "../../../../../docs/spec/fields/conflicts.yaml";

const encoder = new TextEncoder();
const decoder = new TextDecoder("utf-8", { fatal: true });

/** A map key's leaf name, `lp(key)`. */
const named = (key: string): Uint8Array => new Grammar().lp(encoder.encode(key)).bytes;

/** The key a map leaf's name spells. */
const spelled = (name: Uint8Array): Uint8Array => name.subarray(4);

export const whole = (name: Uint8Array): Uint8Array => name;

/**
 * The first byte of a claimed slot's leaf data, then `u64be(claim)` and its value's encoding, none
 * for a slot the fold unset or removed. No value's encoding starts with it.
 */
const CLAIMED = 0xc0;

/** A leaf's claim and its value's encoding, none for a slot its claim unset. */
function claimed(data: Uint8Array): readonly [number, Uint8Array | undefined] {
  if (data[0] !== CLAIMED) return [0, data];
  if (data.length < 9) return [0, undefined];
  const view = new DataView(data.buffer, data.byteOffset + 1, 8);
  const claim = view.getUint32(0) * 2 ** 32 + view.getUint32(4);
  return [claim, data.length > 9 ? data.subarray(9) : undefined];
}

/**
 * The data of a slot holding the value `encoded` encodes (none once unset), claimed by `claim` when
 * it is a fold's.
 */
function data(encoded: Uint8Array | undefined, claim: number): Uint8Array | undefined {
  if (claim === 0) return encoded;
  const held = encoded ?? new Uint8Array(0);
  const out = new Uint8Array(9 + held.length);
  out[0] = CLAIMED;
  const view = new DataView(out.buffer, 1, 8);
  view.setUint32(0, Math.floor(claim / 2 ** 32));
  view.setUint32(4, claim >>> 0);
  out.set(held, 9);
  return out;
}

/** The claim of the leaf at `at`, when the view holds one there. */
function claimOf(view: View, at: number, held: boolean): number {
  if (!held) return 0;
  const out: Leaf[] = [];
  view.span(at, at + 1, out);
  const leaf = out[0];
  return leaf?.data === undefined ? 0 : claimed(leaf.data)[0];
}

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
  /** Its plain keys' values, read off its leaves when first asked (`plain`). */
  #plain: Map<string, Value> | undefined;
  /** Nested keys whose leaf must be rebuilt before a root is read. */
  #stale: Set<string> | undefined;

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
      map.touch(key);
    }
    return map;
  }

  /** The same map, its view shared until either changes it. */
  clone(): Mapping {
    const out = new Mapping(this.view.clone(), this.nested);
    out.#plain = this.#plain === undefined ? undefined : new Map(this.#plain);
    out.#stale = this.#stale === undefined ? undefined : new Set(this.#stale);
    return out;
  }

  /** A nested key's container changed: its leaf names the container's root. */
  touch(key: string): void {
    (this.#stale ??= new Set()).add(key);
  }

  #put(key: string, bytes: Uint8Array, value: Value | undefined): void {
    const name = named(key);
    const [at, held] = find(this.view, name, spelled);
    const data = value === undefined ? undefined : Values.encode(value);
    this.view.replace(at, at + (held ? 1 : 0), [new Row(name, 1, bytes, data)]);
  }

  /**
   * Apply an assignment or an unset of a plain key, a fold's under its `claim`; an entry's (`claim`
   * 0) leaves a slot a fold claimed.
   */
  apply(edit: KeyedEdit, claim: number): void {
    if ((edit.kind !== "assign" && edit.kind !== "unset") || this.nested.has(edit.key))
      throw new EmbeddedInvariantError("sequence: an op a map does not take");
    const name = named(edit.key);
    const [at, held] = find(this.view, name, spelled);
    if (claim === 0 && claimOf(this.view, at, held) > 0) return;
    const value = edit.kind === "assign" ? edit.value : undefined;
    const encoded = value === undefined ? undefined : Values.encode(value);
    const leaves =
      encoded !== undefined
        ? [
            new Row(
              name,
              1,
              new Grammar()
                .byte(0x05)
                .lp(encoder.encode(edit.key))
                .byte(0)
                .raw(Values.hash(encoded)).bytes,
              data(encoded, claim),
            ),
          ]
        : claim === 0
          ? []
          : [new Row(name, 1, new Uint8Array(0), data(undefined, claim))];
    if (held || leaves.length > 0) this.view.replace(at, at + (held ? 1 : 0), leaves);
    if (value === undefined) this.#plain?.delete(edit.key);
    else this.#plain?.set(edit.key, value);
  }

  /**
   * Rebuild the stale nested keys' leaves from their containers' slots (`0x01 ‖ kind ‖ root`), then
   * the map's root, `H(root, 0x05 ‖ tree(L))`.
   */
  root(slots: ReadonlyMap<string, Uint8Array>, hashes: Hashes): Uint8Array {
    for (const key of this.#stale ?? []) {
      const bytes = new Grammar().byte(0x05).lp(encoder.encode(key));
      const slot = slots.get(key);
      if (slot !== undefined) bytes.raw(slot);
      this.#put(key, bytes.bytes, undefined);
    }
    this.#stale = undefined;
    return Digest.root(new Grammar().byte(0x05).raw(this.view.digest(hashes)));
  }

  /** The map a persisted view holds, its plain keys' values read off its leaves when asked. */
  static open(this: void, view: View, nested: ReadonlyMap<string, number>): Mapping {
    return new Mapping(view, nested);
  }

  /** Its plain keys' values, beside their leaves: a whole read of its view. */
  get plain(): ReadonlyMap<string, Value> {
    if (this.#plain !== undefined) return this.#plain;
    const plain = new Map<string, Value>();
    for (const held of this.view.all()) {
      const key = decoder.decode(spelled(held.key));
      if (this.nested.has(key)) continue;
      if (held.data === undefined)
        throw new EmbeddedInvariantError("sequence: a map leaf with no value");
      const [, value] = claimed(held.data);
      if (value !== undefined) plain.set(key, Values.decode(value));
    }
    this.#plain = plain;
    return plain;
  }

  /** The index of each plain key's leaf a fold unset, which renders no member. */
  gone(): number[] {
    const out: number[] = [];
    this.view.all().forEach((held, at) => {
      if (held.data !== undefined && claimed(held.data)[1] === undefined) out.push(at);
    });
    return out;
  }

  /** The nested keys whose leaves a root must rebuild. */
  stale(): string[] {
    return [...(this.#stale ?? [])];
  }

  /** The index of the leaf `key` names, or of the place it would take. */
  rank(key: string): number {
    return find(this.view, named(key), spelled)[0];
  }

  /** A leaf's key, and its plain value: none for a nested key's or a slot a fold unset. */
  static entry(this: void, leaf: Leaf): readonly [string, Value | undefined] {
    const value = leaf.data === undefined ? undefined : claimed(leaf.data)[1];
    return [keyOf(leaf.key), value === undefined ? undefined : Values.decode(value)];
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

  /** The index of each leaf a fold removed, which renders no member. */
  gone(): number[] {
    const out: number[] = [];
    this.view.all().forEach((leaf, at) => {
      if (Members.member(leaf) === undefined) out.push(at);
    });
    return out;
  }

  /** The members in order. */
  members(): Value[] {
    const out: Value[] = [];
    for (const leaf of this.view.all()) {
      const member = Members.member(leaf);
      if (member !== undefined) out.push(member);
    }
    return out;
  }

  /** Its leaves holding a member, in key order: none a fold removed. */
  live(): Leaf[] {
    const out: Leaf[] = [];
    for (const leaf of this.view.all()) {
      if (leaf.data === undefined)
        throw new EmbeddedInvariantError("sequence: a set leaf with no member");
      if (claimed(leaf.data)[1] !== undefined) out.push(leaf);
    }
    return out;
  }

  static added(this: void, value: Value, claim = 0): Row {
    const key = Key.of(value);
    const encoded = Values.encode(value);
    return new Row(
      key,
      1,
      new Grammar().byte(0x06).lp(key).raw(Values.hash(encoded)).bytes,
      data(encoded, claim),
    );
  }

  /** The member a live leaf holds. */
  static decode(this: void, leaf: Leaf): Value {
    const member = Members.member(leaf);
    if (member === undefined)
      throw new EmbeddedInvariantError("sequence: a set leaf with no member");
    return member;
  }

  /** The member a leaf holds: none for a slot a fold removed. */
  static member(this: void, leaf: Leaf): Value | undefined {
    if (leaf.data === undefined)
      throw new EmbeddedInvariantError("sequence: a set leaf with no member");
    const [, member] = claimed(leaf.data);
    if (member === undefined) return undefined;
    const reader = new Reader(member);
    const value = reader.value();
    reader.finish();
    return value;
  }

  /**
   * Apply an add or a remove, a fold's under its `claim`; an entry's (`claim` 0) leaves a member a
   * fold claimed.
   */
  apply(edit: KeyedEdit, claim: number): void {
    if (edit.kind !== "add" && edit.kind !== "remove")
      throw new EmbeddedInvariantError("sequence: an op a set does not take");
    const key = Key.of(edit.value);
    const [at, held] = find(this.view, key, whole);
    if (claim === 0 && claimOf(this.view, at, held) > 0) return;
    const leaves =
      edit.kind === "add"
        ? [Members.added(edit.value, claim)]
        : claim === 0
          ? []
          : [new Row(key, 1, new Uint8Array(0), data(undefined, claim))];
    if (held || leaves.length > 0) this.view.replace(at, at + (held ? 1 : 0), leaves);
  }

  /** `H(root, 0x06 ‖ tree(L))`. */
  root(hashes: Hashes): Uint8Array {
    return Digest.root(new Grammar().byte(0x06).raw(this.view.digest(hashes)));
  }
}
