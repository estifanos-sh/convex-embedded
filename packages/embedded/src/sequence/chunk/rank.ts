/**
 * A framed write's rank ({@link Framed}): one principal's session writes stand in session order,
 * whatever order they commit in, and every other write in commit order. A keyed entry a framed
 * reset wrote keeps that reset's rank as its floor; a framed op of the same principal at or below
 * the floor is no work, and only that principal's framed resets move it. A stamp tie breaks on the
 * frame's chain ({@link Chain}), never its writer or counter, which a rotation moves
 * (`lean/Embedded/Register.lean`, `rotation_agrees`).
 *
 * ```text
 * rank = raw(principal 8) u64(stamp) raw(chain 8) u32(op)
 * ```
 *
 * `crates/sequence/src/chunk/rank.rs` is the same.
 */
import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import type { Framed, Front } from "../../../../../docs/spec/fields/conflicts.yaml";
import type { Chain } from "../../../../../docs/spec/sync/peers.yaml";

/** The bytes of a principal's partition digest a rank names it by. */
export const PRINCIPAL = 8;
/** The bytes of an author's session chain through a frame. */
export const CHAIN = 8;
const SAFE = BigInt(Number.MAX_SAFE_INTEGER);

export class Rank {
  constructor(
    readonly principal: Uint8Array,
    /** The frame's Lamport stamp. */
    readonly stamp: number,
    /** The author's session chain through the frame. */
    readonly chain: Uint8Array,
    /** The op's place among its record's ops in its container. */
    readonly op = 0,
  ) {}

  /** The rank a collected floor of `principal` keeps: below every framed op, each stamped from 1,
   * so it still stands for every other principal ({@link Front}). */
  static held(this: void, principal: Uint8Array): Rank {
    return new Rank(principal, 0, new Uint8Array(CHAIN));
  }

  /** The same record's rank at its op `op`. */
  at(op: number): Rank {
    return new Rank(this.principal, this.stamp, this.chain, op);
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

  /** Whether this rank is of `principal`'s. */
  of(principal: Uint8Array): boolean {
    return Rank.#same(this.principal, principal);
  }

  /** Whether two ranks name one op. */
  equals(other: Rank | undefined): boolean {
    return (
      other !== undefined && Rank.#same(this.principal, other.principal) && this.#order(other) === 0
    );
  }

  #order(other: Rank): number {
    if (this.stamp !== other.stamp) return this.stamp - other.stamp;
    for (let at = 0; at < CHAIN; at++) {
      const a = this.chain[at] ?? 0;
      const b = other.chain[at] ?? 0;
      if (a !== b) return a - b;
    }
    return this.op - other.op;
  }

  static #same(this: void, left: Uint8Array, right: Uint8Array): boolean {
    return left.length === right.length && left.every((byte, at) => right[at] === byte);
  }

  write(out: Bytes): void {
    out.raw(this.principal);
    out.count(this.stamp);
    out.raw(this.chain);
    out.u32(this.op);
  }

  static read(this: void, reader: Reader): Rank {
    const principal = reader.take(PRINCIPAL).slice();
    const value = reader.u64();
    if (value > SAFE) reader.refuse("an integer within 2^53 - 1");
    const chain = reader.take(CHAIN).slice();
    return new Rank(principal, Number(value), chain, reader.u32());
  }
}
