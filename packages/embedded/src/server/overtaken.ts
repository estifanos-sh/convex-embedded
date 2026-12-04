import { ConvexError } from "convex/values";

import { record } from "../lib/record";
import type { Cut } from "../../../../docs/spec/fields/merge.yaml";

/**
 * {@link Cut}: the throw that ends a record's replay once its run writes through the hosted path a
 * held field an earlier record of its call logged, whose hold folds those records only at the
 * call's end: the write would stand below them. It names the record's place in its run, the run's
 * transaction rolls back, and the call answers the records before it, so its device pushes it again
 * on what they left. Its data is the deployment's own, never a client's, as `embeddedMissed` is.
 */
export class Overtaken {
  static encode(this: void, at: number): ConvexError<{ embeddedOvertaken: number }> {
    return new ConvexError({ embeddedOvertaken: at });
  }

  static decode(this: void, error: unknown): number | undefined {
    if (!(error instanceof ConvexError)) return undefined;
    const at = record(error.data)?.embeddedOvertaken;
    return typeof at === "number" ? at : undefined;
  }
}
