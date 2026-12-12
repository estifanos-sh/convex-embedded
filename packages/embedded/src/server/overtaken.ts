import { ConvexError } from "convex/values";

import { record } from "../lib/record";
import type { Cut } from "../../../../docs/spec/fields/merge.yaml";

/** {@link Cut} */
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
