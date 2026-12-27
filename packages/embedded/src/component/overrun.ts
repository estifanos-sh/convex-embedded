import { ConvexError } from "convex/values";
import type { QueryMeta } from "convex/server";

import { EmbeddedError, inadmissible } from "../lib/error";
import { Limit } from "../lib/limit";
import type { Worded } from "../../../../docs/spec/runtime/limits/transactions.yaml";
import type { Priced } from "../../../../docs/spec/sync/pages.yaml";

/** {@link Worded} */
const NESTED = /in a single function execution \(limit: \d+(\.\d)?( bytes| [KMG]i?B)?\)/;

/** {@link Worded} */
const SIZED = /(Arguments for .+ are|return value is) too large \(actual: /;

/** docs/spec/runtime/limits/documents.yaml, Document */
const LIMITED =
  /^(?:Invalid argument `value` for `db\.(?:insert|patch|replace)`: )?(?:Value is too large|Object has too many fields|Document is too nested|Value is too nested|Array length is too long) \(/;

/** {@link Worded}, {@link Priced} */
export class Overrun {
  constructor(private readonly ctx: { meta: Pick<QueryMeta, "getTransactionMetrics"> }) {}

  /** {@link Worded} */
  async refuse(
    error: unknown,
  ): Promise<ConvexError<{ code: string; refusal: string; message: string }> | undefined> {
    if (
      (error instanceof ConvexError && !(error instanceof EmbeddedError)) ||
      !(error instanceof Error)
    )
      return undefined;
    const metrics = await this.ctx.meta.getTransactionMetrics();
    const crossed = Limit.METRICS.find((metric) => metrics[metric].remaining < 0);
    let message: string | undefined;
    if (crossed !== undefined) {
      const { used, remaining } = metrics[crossed];
      message = Limit.text(crossed, used + remaining);
    } else if (LIMITED.test(error.message)) {
      message = error.message;
    } else if (
      error.message.includes("This is a Convex limit") ||
      error.message.includes("ran out of memory") ||
      NESTED.test(error.message) ||
      SIZED.test(error.message)
    ) {
      // {@link Worded}
      const named = Limit.named(error.message);
      message =
        named === undefined
          ? `The transaction would exceed a Convex limit: https://docs.convex.dev/production/state/limits`
          : Limit.text(named);
    }
    return message === undefined ? undefined : inadmissible("limitExceeded", message);
  }
}
