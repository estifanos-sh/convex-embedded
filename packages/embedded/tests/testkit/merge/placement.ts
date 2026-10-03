import { Clock, type Context } from "../../../src/merge/clock";
import type { Frame } from "../../../src/merge/frame";

/** One frame placed: the height its witness resolved to and the context it rebuilt. */
export type Placed = { readonly frame: Frame; readonly height: bigint; readonly context: Context };

/**
 * `frames` in the order a field places them: each once every group its witness names is placed,
 * so a drawn delivery order becomes the causal order the log holds. A frame whose witness never
 * resolves is left out, as a field refuses it.
 */
export function placement(frames: readonly Frame[]): Placed[] {
  const [first] = frames;
  if (first === undefined) return [];
  const clock = new Clock(first.epoch, first.lineage);
  const out: Placed[] = [];
  let pending = [...frames];
  for (let progressed = true; progressed && pending.length > 0;) {
    progressed = false;
    const waiting: Frame[] = [];
    for (const frame of pending) {
      if (clock.missing(frame.witness)) {
        waiting.push(frame);
        continue;
      }
      const resolved = clock.advance(frame.group, frame.root, frame.witness);
      progressed = true;
      if (resolved === undefined || "refused" in resolved) continue;
      out.push({ frame, height: resolved.height, context: resolved.context });
    }
    pending = waiting;
  }
  return out;
}
