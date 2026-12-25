import { ConvexError } from "convex/values";

import { type Unfile, unfiledCrossing } from "../server/batch";
import { hostedError, unwound } from "../lib/error";
import { record } from "../lib/record";
import type { Hold, Prepared } from "../../../../docs/spec/fields/log.yaml";

/** {@link Hold}, {@link Prepared} */
export class Unfiled {
  static encode(this: void, unfile: Unfile): ConvexError<{ embeddedUnfiled: Unfile }> {
    const value = unfiledCrossing.read(unfile);
    if (value === undefined)
      throw hostedError("EMBEDDED_INVARIANT", `a ${unfile.kind} verdict is not of its shape`);
    return unwound({ embeddedUnfiled: value });
  }

  static decode(this: void, input: unknown): Unfile | undefined {
    return unfiledCrossing.read(
      record(record(input instanceof ConvexError ? input.data : input)?.embeddedUnfiled),
    );
  }
}
