/** `crates/sequence/src/fold/seat.rs` is the same. */ import { Id } from "../id";
import type { Side } from "./row";
import type { Seat as SeatLaw } from "../../../../../docs/spec/fields/conflicts.yaml";

export interface Placed {
  readonly id: Id;
  readonly anchor: Id | undefined;
  readonly side: Side;
}

export class Seat {
  /** {@link SeatLaw} */
  static find(
    between: readonly Placed[],
    anchor: Id | undefined,
    side: Side,
    id: Id,
  ): number | undefined {
    const index = new Map<string, number>();
    for (const [at, placed] of between.entries()) index.set(placed.id.key, at);
    const at = anchor === undefined ? undefined : index.get(anchor.key);
    if (anchor !== undefined && at === undefined) return undefined;
    const sibling = (placed: Placed): boolean =>
      placed.side === side &&
      (placed.anchor === undefined ? anchor === undefined : placed.anchor.equals(anchor));
    const owner: (number | null | undefined)[] = Array.from({ length: between.length });
    const chain: number[] = [];
    for (let start = 0; start < between.length; start++) {
      let node: number | undefined = start;
      let found: number | null = null;
      while (node !== undefined) {
        const known = owner[node];
        if (known !== undefined) {
          found = known;
          break;
        }
        chain.push(node);
        const placed: Placed | undefined = between[node];
        if (placed === undefined) break;
        if (sibling(placed)) {
          found = node;
          break;
        }
        node = placed.anchor === undefined ? undefined : index.get(placed.anchor.key);
      }
      for (const held of chain) owner[held] = found;
      chain.length = 0;
    }
    let last: number | undefined;
    for (const [place, top] of owner.entries()) {
      if (top === null || top === undefined) continue;
      const held = between[top];
      if (held !== undefined && Id.compare(held.id, id) > 0) return place;
      last = place;
    }
    if (side === "right" && last !== undefined) return last + 1;
    if (side === "left") return at;
    return at === undefined ? 0 : at + 1;
  }
}
