/**
 * A room's order (docs/spec/sync/peers.yaml, Ranked): the room author, the era, and the rank a
 * write's header alone derives. `crates/sequence/src/room.rs` is the same rule in Rust.
 */
import { compare } from "../../lib/compare";

/** A room author: the account's place in the audience log and the device's in its account log,
 * both from 1; `(0, 0)` is the synthesized source's. */
export interface Author {
  readonly account: number;
  readonly device: number;
}

/** `(successions, removals)`, compared in that order, so a frame anchored past a succession stands
 * above every frame before it. */
export interface Era {
  readonly successions: number;
  readonly removals: number;
}

/** `(era, depth, room author, room turn, op index)`. */
export class Rank {
  constructor(
    readonly era: Era,
    readonly depth: bigint,
    readonly author: Author,
    readonly turn: number,
    readonly op: number,
  ) {}

  /** The order of two authors: by account, then device. */
  static authors(this: void, a: Author, b: Author): number {
    return compare(a.account, b.account) || compare(a.device, b.device);
  }

  /** The order of two eras: by successions, then removals. */
  static eras(this: void, a: Era, b: Era): number {
    return compare(a.successions, b.successions) || compare(a.removals, b.removals);
  }

  /** This rank against `other`: -1, 0 or 1. */
  compare(other: Rank): number {
    return (
      Rank.eras(this.era, other.era) ||
      compare(this.depth, other.depth) ||
      Rank.authors(this.author, other.author) ||
      compare(this.turn, other.turn) ||
      compare(this.op, other.op)
    );
  }
}
