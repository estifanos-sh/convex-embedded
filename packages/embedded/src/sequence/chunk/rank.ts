/** {@link Folded} {@link Framed} */
import { Hasher } from "../../lib/digest";
import { Domain } from "../../lib/domain";
import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import { Rank as Order } from "../room/rank";
import type { Framed } from "../../../../../docs/spec/fields/conflicts.yaml";
import type { Folded } from "../../../../../docs/spec/sync/peers.yaml";

export const PRINCIPAL = 8;

export class Rank {
  constructor(
    readonly principal: Uint8Array,
    readonly room: Order,
    readonly op = 0,
  ) {}

  static room(this: void, principal: Uint8Array, rank: Order): Rank {
    return new Rank(principal, new Order(rank.era, rank.depth, rank.author, rank.turn, 0));
  }

  static roomed(this: void, name: string): Uint8Array {
    return new Hasher(Domain.ROOM_RANK).text(name).finish().subarray(0, PRINCIPAL);
  }

  at(op: number): Rank {
    return new Rank(this.principal, this.room, op);
  }

  admits(floor: Rank | undefined): boolean {
    if (floor === undefined || !Rank.#same(floor.principal, this.principal)) return true;
    return this.#order(floor) > 0;
  }

  moves(floor: Rank | undefined): boolean {
    return floor === undefined || Rank.#same(floor.principal, this.principal);
  }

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
