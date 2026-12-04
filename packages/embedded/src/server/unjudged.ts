import { ConvexError } from "convex/values";

import { record } from "../lib/record";
import type { Deferred, Holding } from "../../../../docs/spec/fields/log.yaml";

/**
 * {@link Deferred}, {@link Holding}: the throw that ends a record's replay once its run renders a
 * row of a held field it names and its call has not tried that row's hold: the hold folds at the
 * call's end, after the run commits, so a hold that would not finish there would leave the
 * record's held rows to the settle beside its committed effects. It names the record's place in its
 * run, the run's transaction rolls back, and the call tries the hold before it runs the record
 * again. Its data is the deployment's own, never a client's, as `embeddedOvertaken` is.
 */
export class Unjudged {
  static encode(this: void, at: number): ConvexError<{ embeddedUnjudged: number }> {
    return new ConvexError({ embeddedUnjudged: at });
  }

  static decode(this: void, error: unknown): number | undefined {
    if (!(error instanceof ConvexError)) return undefined;
    const at = record(error.data)?.embeddedUnjudged;
    return typeof at === "number" ? at : undefined;
  }
}
