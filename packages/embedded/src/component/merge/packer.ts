import { concat, unhex } from "../../merge/identity";
import { vu32, vu64 } from "../../merge/bytes";

const encoder = new TextEncoder();

/** Hex characters of an actor, a group, an operation and a scalar. */
export const ACTOR_HEX = 32;
const GROUP_HEX = 48;
const OPERATION_HEX = 52;
const SCALAR_HEX = 56;
/** The fewest hex characters a spelled text keeps as the bytes they spell. */
const BYTES_HEX = 32;

/**
 * How a spelled text's segment is written: literal text, an id of each width by its actor, or
 * other hex (a digest, an operation's wire bytes) as its bytes.
 */
export const SEGMENT = { text: 0, group: 1, operation: 2, scalar: 3, bytes: 4 } as const;

const WIDTHS: ReadonlyMap<number, number> = new Map([
  [GROUP_HEX, SEGMENT.group],
  [OPERATION_HEX, SEGMENT.operation],
  [SCALAR_HEX, SEGMENT.scalar],
]);

/** The segment a run of hex is written as, or none to keep it as text. */
const segmentOf = (run: string): number | undefined =>
  WIDTHS.get(run.length) ??
  (run.length >= BYTES_HEX && run.length % 2 === 0 ? SEGMENT.bytes : undefined);

const HEX = /[0-9a-f]+/g;

/**
 * An arena page as it is written: counts and counters as LEB128, text and bytes length-framed,
 * and every id as its actor's index among the page's actors, which lead the page, with its
 * counter, ordinal and offset.
 */
export class Packer {
  readonly #parts: Uint8Array[] = [];
  readonly #actors = new Map<string, number>();

  /**
   * The bytes `text` takes spelled: its literal runs framed, an id its reference with its actor's
   * index at two bytes (a page of `LEAF_BYTES` names fewer than 2 ** 14 actors), each actor it names its own bytes once, and a digest its bytes. A page holding
   * texts takes no more than their sizes, since it names each actor once however many name it.
   */
  static size(this: void, text: string): number {
    let size = 0;
    let at = 0;
    const actors = new Set<string>();
    for (const { index, 0: run } of text.matchAll(HEX)) {
      const segment = segmentOf(run);
      if (segment === undefined) continue;
      size += Packer.#literal(text.slice(at, index));
      at = index + run.length;
      size += 1;
      if (segment === SEGMENT.bytes) size += vu32(run.length / 2).length + run.length / 2;
      else {
        const actor = run.slice(0, ACTOR_HEX);
        if (!actors.has(actor)) size += ACTOR_HEX / 2;
        actors.add(actor);
        size += 2 + vu64(BigInt(`0x${run.slice(ACTOR_HEX, GROUP_HEX)}`)).length;
        if (segment !== SEGMENT.group)
          size += vu32(Number.parseInt(run.slice(GROUP_HEX, OPERATION_HEX), 16)).length;
        if (segment === SEGMENT.scalar)
          size += vu32(Number.parseInt(run.slice(OPERATION_HEX), 16)).length;
      }
    }
    return size + Packer.#literal(text.slice(at)) + 1;
  }

  static #literal(this: void, text: string): number {
    if (text.length === 0) return 0;
    const length = encoder.encode(text).length;
    return 1 + vu32(length).length + length;
  }

  byte(value: number): this {
    this.#parts.push(Uint8Array.of(value));
    return this;
  }

  count(value: number): this {
    this.#parts.push(vu32(value));
    return this;
  }

  counter(value: bigint): this {
    this.#parts.push(vu64(value));
    return this;
  }

  raw(bytes: Uint8Array): this {
    this.#parts.push(bytes);
    return this;
  }

  text(value: string): this {
    const bytes = encoder.encode(value);
    this.#parts.push(vu32(bytes.length), bytes);
    return this;
  }

  /** A group, operation or scalar id in hex, by its actor's index and its parts. */
  id(id: string): this {
    const actor = id.slice(0, ACTOR_HEX);
    let index = this.#actors.get(actor);
    if (index === undefined) {
      index = this.#actors.size;
      this.#actors.set(actor, index);
    }
    this.count(index).counter(BigInt(`0x${id.slice(ACTOR_HEX, GROUP_HEX)}`));
    if (id.length > GROUP_HEX) this.count(Number.parseInt(id.slice(GROUP_HEX, OPERATION_HEX), 16));
    if (id.length > OPERATION_HEX) this.count(Number.parseInt(id.slice(OPERATION_HEX), 16));
    return this;
  }

  /**
   * `text` as segments: each id it spells in hex (a whole run of lowercase hex of an id's width)
   * as its reference, any other whole run of at least `BYTES_HEX` lowercase hex of even length
   * (a digest, an operation's wire bytes) as its bytes, and the text between them as it is. Any
   * text reads back exactly as it was written.
   */
  spelled(text: string): this {
    const segments: (() => void)[] = [];
    let at = 0;
    const literal = (end: number) => {
      const run = text.slice(at, end);
      if (run.length > 0) segments.push(() => this.byte(SEGMENT.text).text(run));
    };
    for (const { index, 0: run } of text.matchAll(HEX)) {
      const segment = segmentOf(run);
      if (segment === undefined) continue;
      literal(index);
      at = index + run.length;
      segments.push(() =>
        segment === SEGMENT.bytes
          ? this.byte(segment)
              .count(run.length / 2)
              .raw(unhex(run))
          : this.byte(segment).id(run),
      );
    }
    literal(text.length);
    this.count(segments.length);
    for (const segment of segments) segment();
    return this;
  }

  /** The page: its actors, then everything written to it. */
  get bytes(): Uint8Array<ArrayBuffer> {
    return concat(
      vu32(this.#actors.size),
      ...[...this.#actors.keys()].map((actor) => unhex(actor)),
      ...this.#parts,
    );
  }
}
