import { ConvexError } from "convex/values";
import type { TransactionLimits, TransactionMetrics } from "convex/server";

type Metric = keyof TransactionLimits & keyof TransactionMetrics;

/** Each limit Convex sets one transaction, as https://docs.convex.dev/production/state/limits names it. */
const NAMES: Readonly<Record<Metric, string>> = {
  documentsRead: "documents scanned",
  bytesRead: "bytes of data read",
  databaseQueries: "index ranges read",
  documentsWritten: "documents written",
  bytesWritten: "bytes of data written",
  functionsScheduled: "functions scheduled",
  scheduledFunctionArgsBytes: "bytes of scheduled function arguments",
};

type Read = "documentsRead" | "bytesRead" | "databaseQueries";

const READS: readonly Read[] = ["documentsRead", "bytesRead", "databaseQueries"];

const METRICS: readonly Metric[] = [
  "documentsRead",
  "bytesRead",
  "databaseQueries",
  "documentsWritten",
  "bytesWritten",
  "functionsScheduled",
  "scheduledFunctionArgsBytes",
];

/**
 * A transaction's share of Convex's limits. A write that would cross one is refused
 * `EMBEDDED_INADMISSIBLE` `limitExceeded`, naming the limit, as the Bounds law refuses a row past
 * a Convex document's: the replay runs under the push's remaining budget less what its settlement
 * spends, so a refused replay still settles in the same transaction, typed and never retried.
 */
export class Budget {
  /**
   * What a push reads after its replay to settle it refused: the failure settlement's commit
   * (`tests/server/budget.ts` holds it within this). A refused replay's writes roll back, and its
   * reads stay counted, so only reads are reserved.
   */
  static readonly RESERVE: Readonly<Record<Read, number>> = {
    documentsRead: 256,
    bytesRead: 1_048_576,
    databaseQueries: 128,
  };

  /** The limits a nested replay runs under: what the transaction has left to read, less the reserve. */
  static nested(metrics: TransactionMetrics): TransactionLimits {
    return Object.fromEntries(
      READS.map((metric) => [
        metric,
        Math.max(0, metrics[metric].remaining - Budget.RESERVE[metric]),
      ]),
    );
  }

  /** The error a hosted call's caller sees for `error`: typed when it is past a Convex limit. */
  static async refusedHosted(
    meta: { getTransactionMetrics(): Promise<TransactionMetrics> },
    error: unknown,
  ): Promise<ConvexError<{ code: string; refusal: string; message: string }> | undefined> {
    const refusal = await Budget.refused(meta, error);
    return refusal === undefined
      ? undefined
      : new ConvexError({
          code: "EMBEDDED_INADMISSIBLE",
          refusal: "limitExceeded",
          message: refusal,
        });
  }

  /**
   * The refusal `error` is, when it is Convex refusing the transaction past one of its limits:
   * a limit the metrics show crossed, else an untyped error that names one. A typed error is never
   * one, and reads no metrics.
   */
  static async refused(
    meta: { getTransactionMetrics(): Promise<TransactionMetrics> },
    error: unknown,
  ): Promise<string | undefined> {
    if (error instanceof ConvexError || !(error instanceof Error)) return undefined;
    const metrics = await meta.getTransactionMetrics();
    const crossed = METRICS.find((metric) => metrics[metric].remaining < 0);
    if (crossed !== undefined) return Budget.#named(crossed, metrics[crossed]);
    return error.message.includes("This is a Convex limit")
      ? `The transaction would exceed a Convex limit: ${error.message}`
      : undefined;
  }

  static #named(metric: Metric, { used, remaining }: TransactionMetrics[Metric]): string {
    return (
      `The transaction would exceed Convex's limit of ${used + remaining} ${NAMES[metric]} in ` +
      "one transaction: https://docs.convex.dev/production/state/limits"
    );
  }
}
