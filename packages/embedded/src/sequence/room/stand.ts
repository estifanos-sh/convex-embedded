/**
 * A cell's standing reset (docs/spec/sync/peers.yaml, Ranked): of its placed resets, given from the
 * greatest rank down, the first whose record the record floor does not absorb. The record floor
 * absorbs every placed reset ranked below its cell's landed source, so no reset at or below the
 * floor stands; the sums ranked above the standing reset add over it, and where none stands every
 * sum adds over the landed content, for under Convex's order a sum commits after everything the
 * answer holds. `crates/sequence/src/room.rs` (`stand`) is the same rule in Rust.
 */
import type { Rank } from "./rank";

/** A placed reset, and whether the record floor absorbs its record. */
export interface Reset {
  readonly rank: Rank;
  readonly absorbed: boolean;
}

/** The standing reset of `resets`, given from the greatest rank down. */
export function stand(resets: readonly Reset[]): Rank | undefined {
  return resets.find((reset) => !reset.absorbed)?.rank;
}
