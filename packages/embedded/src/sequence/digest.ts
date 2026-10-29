/**
 * The visible digest: what renders, with its identities, hashed history- independently. Its grammar
 * frames integers fixed-width and big-endian and a variable part as `lp(x) = u32be(len) ‖ x`; each
 * hash is `H(domain, bytes)` under a registered `visible/*` domain. A container's leaves, keyed and
 * ordered by its kind's rule, close a content-defined page after an item whose key's level exceeds
 * the page's, pages of pages up to the first level that closes none, and the container's root is
 * over that tree (or its slot). A nested container is its parent's slot by its root, so a field has
 * one root. `Pager` computes a whole state's root. `crates/sequence/src/digest.rs` computes the
 * same bytes.
 */
import type { Value } from "convex/values";

import { Hasher } from "../lib/digest";
import { Domain } from "../lib/domain";
import type { Id } from "./id";
import { Values } from "./values";

const LEVEL_CAP = 51;

/** The role tag of a text's leaves and of a rich text's marks. */
export const TEXT = 0x01;
export const RICH = 0x02;
export const MARK = 0x0a;
/** A rich text's mark an unsequenced record claims, held only by a device's overlay. */
export const CLAIM = 0x0b;
/** A rich text's stretch's first scalar under its key, in the starts its marks are found by. */
export const START = 0x0c;

/** A leaf's or a page's bytes, framed as the grammar frames them. */
export class Grammar {
  #buffer: Uint8Array;
  #at = 0;

  constructor(capacity = 64) {
    this.#buffer = new Uint8Array(capacity);
  }

  get bytes(): Uint8Array {
    return this.#buffer.slice(0, this.#at);
  }

  #room(bytes: number): Uint8Array {
    const needed = this.#at + bytes;
    if (needed > this.#buffer.length) {
      const grown = new Uint8Array(Math.max(needed, this.#buffer.length * 2));
      grown.set(this.#buffer.subarray(0, this.#at));
      this.#buffer = grown;
    }
    return this.#buffer;
  }

  byte(value: number): this {
    this.#room(1)[this.#at++] = value;
    return this;
  }

  u16(value: number): this {
    const buffer = this.#room(2);
    buffer[this.#at++] = (value >>> 8) & 0xff;
    buffer[this.#at++] = value & 0xff;
    return this;
  }

  u32(value: number): this {
    const buffer = this.#room(4);
    buffer[this.#at++] = (value >>> 24) & 0xff;
    buffer[this.#at++] = (value >>> 16) & 0xff;
    buffer[this.#at++] = (value >>> 8) & 0xff;
    buffer[this.#at++] = value & 0xff;
    return this;
  }

  raw(bytes: Uint8Array): this {
    this.#room(bytes.length).set(bytes, this.#at);
    this.#at += bytes.length;
    return this;
  }

  /** `lp(x) = u32be(len) ‖ x`. */
  lp(bytes: Uint8Array): this {
    return this.u32(bytes.length).raw(bytes);
  }

  id(id: Id): this {
    return this.raw(id.bytes);
  }

  /** `opt(x)`: `0x00`, or `0x01 ‖ x`. */
  optId(id: Id | undefined): this {
    return id === undefined ? this.byte(0) : this.byte(1).id(id);
  }

  /** `val(v)`. */
  value(value: Value): this {
    return this.raw(Values.digest(value));
  }
}

/** `domain`'s hash: `hasher` started again when one is handed, else a new one. */
const start = (domain: Domain, hasher: Hasher | undefined): Hasher =>
  hasher === undefined ? new Hasher(domain) : hasher.reset(domain);

export class Digest {
  /** `H(leaf, leaf bytes)`, in `hasher` and written `into` when they are handed. */
  static leaf(bytes: Uint8Array, hasher?: Hasher, into?: Uint8Array): Uint8Array {
    return start(Domain.VISIBLE_LEAF, hasher).fixed(bytes).finish(into);
  }

  /** `⌊clz256(H(level, key))/5⌋`, capped at 51: the content-defined boundary a key makes. */
  static level(key: Uint8Array, hasher?: Hasher): number {
    return Digest.#level(start(Domain.VISIBLE_LEVEL, hasher).fixed(key).finish());
  }

  /**
   * The level of a leaf that weighs `bytes` in a tree whose pages close about every `budget`
   * bytes: its key's `level`, and at least 1 when `u32be(H(level, key)[28..32]) / 2^32` falls below
   * `bytes / budget`, so a page closes after a heavy leaf as often as it holds `budget` bytes.
   */
  static sized(key: Uint8Array, bytes: number, budget: number, hasher?: Hasher): number {
    const hash = start(Domain.VISIBLE_LEVEL, hasher).fixed(key).finish();
    const level = Digest.#level(hash);
    if (level > 0) return level;
    const tail =
      (hash[28] as number) * 0x100_0000 +
      (hash[29] as number) * 0x1_0000 +
      (hash[30] as number) * 0x100 +
      (hash[31] as number);
    return tail * budget < bytes * 0x1_0000_0000 ? 1 : 0;
  }

  static #level(this: void, hash: Uint8Array): number {
    let zeros = 0;
    for (const byte of hash) {
      if (byte === 0) zeros += 8;
      else {
        zeros += Math.clz32(byte) - 24;
        break;
      }
    }
    return Math.min(Math.floor(zeros / 5), LEVEL_CAP);
  }

  /**
   * `H(page, u8(level) ‖ u32be(count) ‖ child digests)`, in `hasher` and written `into` when they
   * are handed.
   */
  static page(
    level: number,
    digests: readonly Uint8Array[],
    hasher?: Hasher,
    into?: Uint8Array,
  ): Uint8Array {
    const count = digests.length;
    const head = Uint8Array.of(
      level,
      count >>> 24,
      (count >>> 16) & 0xff,
      (count >>> 8) & 0xff,
      count & 0xff,
    );
    const out = start(Domain.VISIBLE_PAGE, hasher).fixed(head);
    for (const digest of digests) out.fixed(digest);
    return out.finish(into);
  }

  /** `tree(L) = H(tree, u8(top) ‖ digest(top))`, `tree(∅) = H(tree, 0xFF)`. */
  static tree(top: { readonly id: Uint8Array; readonly level: number } | undefined): Uint8Array {
    const bytes =
      top === undefined ? new Grammar().byte(0xff) : new Grammar().byte(top.level).raw(top.id);
    return new Hasher(Domain.VISIBLE_TREE).fixed(bytes.bytes).finish();
  }

  /** `H(root, parts)`: `kind ‖ tree`, `0x02 ‖ tree(text) ‖ tree(marks)`, or `kind ‖ slot`. */
  static root(parts: Grammar): Uint8Array {
    return new Hasher(Domain.VISIBLE_ROOT).fixed(parts.bytes).finish();
  }

  /** A text field's root over the tree whose top is `top`. */
  static text(top: { readonly id: Uint8Array; readonly level: number } | undefined): Uint8Array {
    return Digest.root(new Grammar().byte(TEXT).raw(Digest.tree(top)));
  }
}
