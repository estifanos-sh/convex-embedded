import { ACTOR_BYTES, concat, groupCounter, unbinary } from "../../merge/identity";
import { vu32, vu64 } from "../../merge/bytes";
import { operationOrdinal, scalarOffset } from "../../merge/frame";

const encoder = new TextEncoder();

/** Bytes of a group and an operation id. */
const GROUP = 24;
const OPERATION = 26;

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

  /** A group, operation or scalar id, by its actor's index and its parts. */
  id(id: string): this {
    const actor = id.slice(0, ACTOR_BYTES);
    let index = this.#actors.get(actor);
    if (index === undefined) {
      index = this.#actors.size;
      this.#actors.set(actor, index);
    }
    this.count(index).counter(groupCounter(id));
    if (id.length > GROUP) this.count(operationOrdinal(id));
    if (id.length > OPERATION) this.count(scalarOffset(id));
    return this;
  }

  /** The page: its actors, then everything written to it. */
  get bytes(): Uint8Array<ArrayBuffer> {
    return concat(
      vu32(this.#actors.size),
      ...[...this.#actors.keys()].map((actor) => unbinary(actor)),
      ...this.#parts,
    );
  }
}
