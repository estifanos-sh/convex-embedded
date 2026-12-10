/**
 * A room write's rank ({@link Ranked}, {@link Framed}): every write of a room row stands in the
 * room's order, `(era, depth, room author, room turn)`, whatever order it commits in, under the
 * room's principal, and every other write in commit order. A keyed entry a framed reset wrote keeps
 * that reset's rank as its floor; a framed op of the same principal at or below the floor is no
 * work, and only that principal's framed resets move it (`lean/Embedded/RoomOrder.lean`,
 * `held_agree`).
 *
 * ```text
 * rank = raw(principal 8) u32(successions) u32(removals) u64(depth) u32(account) u32(device)
 *        u32(turn) u32(op)
 * ```
 *
 * `crates/sequence/src/chunk/rank.rs` is the same.
 */
import { Hasher } from "../../lib/digest";
import { Domain } from "../../lib/domain";
import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import { Rank as Order } from "../room/rank";
import type { Framed } from "../../../../../docs/spec/fields/conflicts.yaml";
import type { Ranked } from "../../../../../docs/spec/sync/peers.yaml";

/** The bytes of a principal's digest a rank names it by. */
export const PRINCIPAL = 8;

export class Rank {
  constructor(
    readonly principal: Uint8Array,
    /** The room write's order, its op index 0. */
    readonly room: Order,
    /** The op's place among its record's ops in its container. */
    readonly op = 0,
  ) {}

  /** The rank of a room record's first op, its frame's room rank `rank` under the room's
   * principal (`Rank.roomed`). */
  static room(this: void, principal: Uint8Array, rank: Order): Rank {
    return new Rank(principal, new Order(rank.era, rank.depth, rank.author, rank.turn, 0));
  }

  /** The principal every write of the room `name` ranks under. */
  static roomed(this: void, name: string): Uint8Array {
    return new Hasher(Domain.ROOM_RANK).text(name).finish().subarray(0, PRINCIPAL);
  }

  /** The same record's rank at its op `op`. */
  at(op: number): Rank {
    return new Rank(this.principal, this.room, op);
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
    return this.room.compare(other.room) || this.op - other.op;
  }

  static #same(this: void, left: Uint8Array, right: Uint8Array): boolean {
    return left.length === right.length && left.every((byte, at) => right[at] === byte);
  }

  write(out: Bytes): void {
    out.raw(this.principal);
    out.u32(this.room.era.successions);
    out.u32(this.room.era.removals);
    out.u64(this.room.depth);
    out.u32(this.room.author.account);
    out.u32(this.room.author.device);
    out.u32(this.room.turn);
    out.u32(this.op);
  }

  static read(this: void, reader: Reader): Rank {
    const principal = reader.take(PRINCIPAL).slice();
    const era = { successions: reader.u32(), removals: reader.u32() };
    const depth = reader.u64();
    const author = { account: reader.u32(), device: reader.u32() };
    const order = new Order(era, depth, author, reader.u32(), 0);
    return new Rank(principal, order, reader.u32());
  }
}
