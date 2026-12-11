/** {@link Ranked} */
import { compare } from "../../lib/compare";
import type { Ranked } from "../../../../../docs/spec/sync/peers.yaml";

export interface Author {
  readonly account: number;
  readonly device: number;
}

export interface Era {
  readonly successions: number;
  readonly removals: number;
}

export class Rank {
  constructor(
    readonly era: Era,
    readonly depth: bigint,
    readonly author: Author,
    readonly turn: number,
    readonly op: number,
  ) {}

  static authors(this: void, a: Author, b: Author): number {
    return compare(a.account, b.account) || compare(a.device, b.device);
  }

  static eras(this: void, a: Era, b: Era): number {
    return compare(a.successions, b.successions) || compare(a.removals, b.removals);
  }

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
