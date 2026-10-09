import { concat, unhex } from "../../merge/identity";
import { vu32, vu64 } from "../../merge/bytes";

const encoder = new TextEncoder();

/** Hex characters of an actor, a group and an operation. */
export const ACTOR_HEX = 32;
const GROUP_HEX = 48;
const OPERATION_HEX = 52;

/**
 * An arena page or entry as it is written: counts and counters as LEB128, text and bytes framed,
 * and every id as its actor's index among the page's actors, which lead the page, with its
 * counter, ordinal and offset.
 */
export class Packer {
  readonly #parts: Uint8Array[] = [];
  readonly #actors = new Map<string, number>();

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

  /** `bytes` behind their length. */
  framed(bytes: Uint8Array): this {
    this.#parts.push(vu32(bytes.length), bytes);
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

  /** The page: its actors, then everything written to it. */
  get bytes(): Uint8Array<ArrayBuffer> {
    return concat(
      vu32(this.#actors.size),
      ...[...this.#actors.keys()].map((actor) => unhex(actor)),
      ...this.#parts,
    );
  }
}
