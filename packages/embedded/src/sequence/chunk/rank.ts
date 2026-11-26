/**
 * A framed write's rank ({@link Framed}): one principal's session writes stand in session order,
 * whatever order they commit in, and every other write in commit order. A keyed entry a framed
 * reset wrote keeps that reset's rank as its floor; a framed op of the same principal at or below
 * the floor is no work, and only that principal's framed resets move it.
 *
 * ```text
 * rank = raw(principal 8) u64(stamp) raw(writer 17) u64(counter) u32(op)
 * ```
 *
 * `crates/sequence/src/chunk/rank.rs` is the same.
 */
import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import type { Framed } from "../../../../../docs/spec/fields/conflicts.yaml";

/** The bytes of a principal's partition digest a rank names it by. */
export const PRINCIPAL = 8;
const WRITER = 17;
const SAFE = BigInt(Number.MAX_SAFE_INTEGER);

export class Rank {
  constructor(
    readonly principal: Uint8Array,
    /** The frame's Lamport stamp. */
    readonly stamp: number,
    /** The writer that signed the record. */
    readonly writer: Uint8Array,
    readonly counter: number,
    /** The op's place among its record's ops in its container. */
    readonly op = 0,
  ) {}

  /** The same record's rank at its op `op`. */
  at(op: number): Rank {
    return new Rank(this.principal, this.stamp, this.writer, this.counter, op);
  }

  /** Whether an op of this rank stands over `floor`: always for another principal's floor, and
   * for the same principal's only past it. */
  admits(floor: Rank | undefined): boolean {
    if (floor === undefined || !Rank.#same(floor.principal, this.principal)) return true;
    return this.#order(floor) > 0;
  }

  /** Whether a framed reset of this rank sets the floor where `floor` stands: where none stands,
   * and over its own principal's. Every other write leaves a floor standing, so a write its
   * principal superseded is never brought back by a write between them. */
  moves(floor: Rank | undefined): boolean {
    return floor === undefined || Rank.#same(floor.principal, this.principal);
  }

  /** Whether two ranks name one op. */
  equals(other: Rank | undefined): boolean {
    return (
      other !== undefined && Rank.#same(this.principal, other.principal) && this.#order(other) === 0
    );
  }

  #order(other: Rank): number {
    if (this.stamp !== other.stamp) return this.stamp - other.stamp;
    for (let at = 0; at < WRITER; at++) {
      const a = this.writer[at] ?? 0;
      const b = other.writer[at] ?? 0;
      if (a !== b) return a - b;
    }
    if (this.counter !== other.counter) return this.counter - other.counter;
    return this.op - other.op;
  }

  static #same(this: void, left: Uint8Array, right: Uint8Array): boolean {
    return left.length === right.length && left.every((byte, at) => right[at] === byte);
  }

  write(out: Bytes): void {
    out.raw(this.principal);
    out.count(this.stamp);
    out.raw(this.writer);
    out.count(this.counter);
    out.u32(this.op);
  }

  static read(this: void, reader: Reader): Rank {
    const principal = reader.take(PRINCIPAL).slice();
    const stamp = Rank.#safe(reader);
    const writer = reader.take(WRITER).slice();
    const counter = Rank.#safe(reader);
    return new Rank(principal, stamp, writer, counter, reader.u32());
  }

  static #safe(this: void, reader: Reader): number {
    const value = reader.u64();
    if (value > SAFE) reader.refuse("an integer within 2^53 - 1");
    return Number(value);
  }
}
