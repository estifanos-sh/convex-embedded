import { ConvexError } from "convex/values";

import { record } from "../lib/record";
import type { Holding } from "../../../../docs/spec/fields/log.yaml";

/**
 * {@link Holding}: the throw that rolls a run back whole where the trial of its rows' hold, made
 * with the records it commits, does not hold, for the hold at the call's end folds the rows with
 * those records. It names how many records the run committed; the call runs fewer again, the
 * last alone, tried before its run. Its data is the deployment's own, never a client's, as
 * `embeddedOvertaken` is.
 */
export class Untried {
  static encode(this: void, at: number): ConvexError<{ embeddedUntried: number }> {
    return new ConvexError({ embeddedUntried: at });
  }

  static decode(this: void, error: unknown): number | undefined {
    if (!(error instanceof ConvexError)) return undefined;
    const at = record(error.data)?.embeddedUntried;
    return typeof at === "number" ? at : undefined;
  }
}
