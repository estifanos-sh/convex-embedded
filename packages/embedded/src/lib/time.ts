import type { Time } from "../../../../docs/engineering/shape.yaml";
// docs/spec/runtime/globals.yaml, Drawn
const wall = Date.now;

/** {@link Time} */
export function getTimerTime(): number {
  return globalThis.performance.now();
}

/** {@link Time} */
export function getWallTime(): number {
  return wall();
}
