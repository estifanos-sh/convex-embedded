import { ConvexError } from "convex/values";
import type { QueryMeta, TransactionMetrics } from "convex/server";

import { Limit, type Metric, type Usage } from "../lib/limit";
import { LIMITS } from "../lib/limits";

/**
 * How convex-backend words a nested run past the `transactionLimits` its caller set, which carries
 * no "This is a Convex limit" (finding 58): "Too many documents read in a single function
 * execution (limit: 48)".
 */
const NESTED = /in a single function execution \(limit: \d+\)/;

/**
 * What one transaction may still spend, as Convex itself counts it
 * (`ctx.meta.getTransactionMetrics`, convex-js `src/server/meta.ts`, 1.46.0;
 * https://docs.convex.dev/production/state/limits): the deployment's side of the device's
 * simulated `Meter` (`runtime/meter.ts`), over the same limits and refusal text ({@link Limit}).
 * Convex spends a transaction's metrics itself, so this meter only reads what is left and holds
 * back a reserve for the work after a step.
 */
export class Meter {
  /**
   * What a push reads after a replay to settle it refused: the failure settlement's commit, which
   * stays within this. A refused replay's writes roll back and its reads stay counted, so only
   * reads are reserved.
   */
  static readonly SETTLE: Partial<Usage> = {
    documentsRead: 256,
    bytesRead: LIMITS.documentBytes,
    databaseQueries: 128,
  };

  /**
   * What a component step keeps back for the step it admits and the writes and schedules after
   * it: a few whole documents read and written, and the ranges and documents they cost.
   */
  static readonly STEP: Partial<Usage> = {
    databaseQueries: 64,
    documentsRead: 256,
    documentsWritten: 256,
    bytesRead: 4 * LIMITS.documentBytes,
    bytesWritten: 4 * LIMITS.documentBytes,
  };

  /**
   * The ceilings a nested call ran under once handed {@link residual} as its `transactionLimits`,
   * which Convex adds to what the transaction had spent (convex-backend `database/src/transaction.rs`
   * `set_transaction_limits`): they name a refusal only the call's text names.
   */
  #handed: Usage | undefined;

  constructor(private readonly ctx: { meta: QueryMeta }) {}

  /**
   * What the transaction may still spend of each metric less `reserve`, never below none: the
   * limits a nested call runs under.
   */
  async residual(reserve: Partial<Usage> = {}): Promise<Usage> {
    return this.#hand(await this.ctx.meta.getTransactionMetrics(), reserve);
  }

  /**
   * {@link residual}, or nothing once the transaction has read into `reserve`: one read of the
   * metrics for both.
   */
  async within(reserve: Partial<Usage>): Promise<Usage | undefined> {
    const metrics = await this.ctx.meta.getTransactionMetrics();
    const left = Meter.#left(metrics, reserve);
    return Limit.METRICS.every((metric) => left[metric] >= 0)
      ? this.#hand(metrics, reserve)
      : undefined;
  }

  #hand(metrics: TransactionMetrics, reserve: Partial<Usage>): Usage {
    const left = Meter.#left(metrics, reserve);
    const handed = { ...left };
    for (const metric of Limit.METRICS) {
      left[metric] = Math.max(0, left[metric]);
      handed[metric] = metrics[metric].used + left[metric];
    }
    this.#handed = handed;
    return left;
  }

  /** Whether the transaction still holds `reserve` back: false once it read into it. */
  async reserve(reserve: Partial<Usage>): Promise<boolean> {
    const left = Meter.#left(await this.ctx.meta.getTransactionMetrics(), reserve);
    return Limit.METRICS.every((metric) => left[metric] >= 0);
  }

  /**
   * How many documents the next range may take, up to `want`, past {@link STEP}; 0 once spent. A
   * component cannot bound a read by bytes (`paginate`, the one read that takes
   * `maximumBytesRead`, is refused outside the app as `PaginationUnsupportedInComponents`), so a
   * range takes only as many documents as fit what is left were each as large as a document may
   * be, read and then written; the range itself costs one index range.
   */
  async room(want: number): Promise<number> {
    const left = Meter.#left(await this.ctx.meta.getTransactionMetrics(), Meter.STEP);
    if (left.databaseQueries < 1) return 0;
    return Math.max(
      0,
      Math.min(
        want,
        left.documentsRead,
        left.documentsWritten,
        Math.floor(left.bytesRead / LIMITS.documentBytes),
        Math.floor(left.bytesWritten / LIMITS.documentBytes),
      ),
    );
  }

  /** Whether a step that reads and writes a whole document may no longer start. */
  async spent(): Promise<boolean> {
    return (await this.room(1)) === 0;
  }

  /**
   * The typed refusal `error` is, when it is Convex refusing the transaction past one of its
   * limits: a limit the metrics show crossed, else one only the text of an error from a nested
   * call names. A typed error is never one, and reads no metrics.
   */
  async refuse(
    error: unknown,
  ): Promise<ConvexError<{ code: string; refusal: string; message: string }> | undefined> {
    if (error instanceof ConvexError || !(error instanceof Error)) return undefined;
    const metrics = await this.ctx.meta.getTransactionMetrics();
    const crossed = Limit.METRICS.find((metric) => metrics[metric].remaining < 0);
    let message: string | undefined;
    if (crossed !== undefined) {
      const { used, remaining } = metrics[crossed];
      message = Limit.text(crossed, used + remaining);
    } else if (error.message.includes("This is a Convex limit") || NESTED.test(error.message)) {
      // A nested run past its own `transactionLimits` leaves the outer metrics uncrossed, so only
      // its text names the limit. That text is untrusted (an application can throw it), so the
      // refusal names the ceiling this meter handed the run, never the message.
      const named = Limit.named(error.message);
      message =
        named === undefined
          ? `The transaction would exceed a Convex limit: https://docs.convex.dev/production/state/limits`
          : Limit.text(named, this.#handed?.[named]);
    }
    return message === undefined
      ? undefined
      : new ConvexError({ code: "EMBEDDED_INADMISSIBLE", refusal: "limitExceeded", message });
  }

  static #left(metrics: TransactionMetrics, reserve: Partial<Usage>): Record<Metric, number> {
    const left = { ...Limit.OF };
    for (const metric of Limit.METRICS)
      left[metric] = metrics[metric].remaining - (reserve[metric] ?? 0);
    return left;
  }
}
