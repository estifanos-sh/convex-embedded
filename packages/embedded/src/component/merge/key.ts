import { vu32 } from "../../merge/bytes";
import { decodeOperationText, decodeScalarText, idText, ROOT } from "../../merge/frame";
import { binary, unbinary } from "../../merge/identity";
import type { MergeScalar } from "../../merge/model";
import { scalarKeyBytes } from "../../merge/state";
import { Finding } from "./tree";

const utf8 = new TextEncoder();
const decoder = new TextDecoder("utf-8", { fatal: true });

/** Bytes of an operation id, which names a container; the root is named by as many zeros. */
const OPERATION = 26;
const ROOT_NAME = "\0".repeat(OPERATION);
/** Bytes of an order page's name as a key spells it: a tag byte, and the hash prefix naming it. */
const PAGE = 7;
/** An order page's name: the first page at its level, or the hash prefix of the item starting it. */
const START = "^";
const NAME = 6;

/** What a values-index key names, its leading byte. */
export const TAG = {
  cell: 1,
  count: 2,
  operation: 3,
  top: 4,
  map: 16,
  set: 17,
  tree: 18,
  mark: 19,
  piece: 20,
  element: 21,
  bound: 22,
  spot: 23,
} as const;

/** Bytes of a key that name its scope, by its tag: the tag and its container (a spot's home too). */
const SCOPES: ReadonlyMap<number, number> = new Map([
  [TAG.map, 1 + OPERATION],
  [TAG.set, 1 + OPERATION],
  [TAG.tree, 1 + OPERATION],
  [TAG.mark, 1 + OPERATION],
  [TAG.piece, 1 + OPERATION],
  [TAG.element, 1 + OPERATION],
  [TAG.bound, 1 + OPERATION],
  [TAG.spot, 1 + OPERATION + PAGE],
]);

/**
 * A values-index key: a tag byte and its parts, ids as their bytes, held as a byte string (each
 * character one byte), which JavaScript can key a map by and which compares as its bytes do. A
 * scoped key's scope is a prefix of it whose length its tag decides, so every key of one scope
 * sits under that scope's hash.
 */
export class Key {
  static #id(id: string): string {
    if (decodeOperationText(id) === undefined && decodeScalarText(id) === undefined)
      throw new Finding(`arena id ${idText(id)} is malformed`);
    return id;
  }

  /** A container in its fixed width, so a scope's length is its tag's. */
  static #container(container: string): string {
    if (container === ROOT) return ROOT_NAME;
    if (decodeOperationText(container) === undefined)
      throw new Finding(`arena container ${idText(container)} is malformed`);
    return container;
  }

  static #tagged(tag: number, container: string): string {
    return String.fromCharCode(tag) + Key.#container(container);
  }

  /** An order page's name in its fixed width: the first page, another by its hash, or none yet. */
  static #page(name: string): string {
    if (name === START) return "\0".repeat(PAGE);
    if (name === "") return `\x02${"\0".repeat(PAGE - 1)}`;
    if (name.length !== NAME) throw new Finding(`order key ${idText(name)} is malformed`);
    return `\x01${name}`;
  }

  static cell(this: void, container: string): string {
    return Key.#tagged(TAG.cell, container);
  }

  static count(this: void, container: string): string {
    return Key.#tagged(TAG.count, container);
  }

  /** An operation's own entry: what it creates or places, and where. */
  static operation(this: void, id: string): string {
    return String.fromCharCode(TAG.operation) + Key.#id(id);
  }

  /** A sequence or text container's top page. */
  static top(this: void, container: string): string {
    return Key.#tagged(TAG.top, container);
  }

  static map(this: void, container: string, name: string): string {
    return Key.#tagged(TAG.map, container) + binary(utf8.encode(name));
  }

  static set(this: void, container: string, member: MergeScalar): string {
    return Key.#tagged(TAG.set, container) + binary(scalarKeyBytes(member));
  }

  static tree(this: void, container: string, id: string): string {
    return Key.#tagged(TAG.tree, container) + Key.#id(id);
  }

  static mark(this: void, container: string, id: string): string {
    return Key.#tagged(TAG.mark, container) + Key.#id(id);
  }

  /** One piece of an operation's bytes, scoped under the operation. */
  static piece(this: void, id: string, index: number): string {
    return String.fromCharCode(TAG.piece) + Key.#id(id) + binary(vu32(index));
  }

  /** The placements of an element no insert in its container introduces. */
  static element(this: void, container: string, id: string): string {
    return Key.#tagged(TAG.element, container) + Key.#id(id);
  }

  /** The marks bounded at `anchor` (a scalar, or the text's start). */
  static bound(this: void, container: string, anchor: string): string {
    return Key.#tagged(TAG.bound, container) + (anchor === START ? "" : Key.#id(anchor));
  }

  /** Where an item a split moved out of its `home` leaf sits, scoped under that home. */
  static spot(this: void, container: string, home: string, id: string): string {
    return Key.#tagged(TAG.spot, container) + Key.#page(home) + Key.#id(id);
  }

  /** The scope every key of `tag` in `container` shares. */
  static scope(
    this: void,
    tag: typeof TAG.map | typeof TAG.set | typeof TAG.tree,
    container: string,
  ) {
    return Key.#tagged(tag, container);
  }

  /** The scope `key` sits in, by its tag; none for an unscoped key. */
  static scopeOf(this: void, key: string): string | undefined {
    const length = SCOPES.get(key.charCodeAt(0));
    return length === undefined || key.length < length ? undefined : key.slice(0, length);
  }

  static tag(this: void, key: string): number {
    return key.charCodeAt(0);
  }

  /** The name a map key holds. */
  static name(this: void, key: string): string {
    try {
      return decoder.decode(unbinary(key.slice(1 + OPERATION)));
    } catch {
      throw new Finding("arena map key is malformed");
    }
  }

  /** The container a key names; `null` for the root. */
  static container(this: void, key: string): string | null {
    const name = key.slice(1, 1 + OPERATION);
    return name === ROOT_NAME ? null : name;
  }
}
