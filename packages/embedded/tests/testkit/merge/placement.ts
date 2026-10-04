import { Arena, type Placement } from "../../../src/component/merge/arena";
import type { Frame } from "../../../src/merge/frame";

/** One frame placed: the height its witness resolved to and the context it rebuilt. */
export type Placed = Placement;

/** `frames` in the order a field places them, as `Arena.placed` places them. */
export function placement(frames: readonly Frame[]): Placed[] {
  return Arena.placed(frames);
}
