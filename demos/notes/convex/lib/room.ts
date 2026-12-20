import type { TransactionMetrics } from "convex/server";

/** Convex's largest document (https://docs.convex.dev/production/state/limits). */
const DOCUMENT = 2 ** 20;

/**
 * Whether a batch's transaction has room for one more step and then its continuation, by the
 * headroom Convex reports against its per-transaction limits: a step reads the next row and one
 * more, writes at most two, each at most {@link DOCUMENT}, and schedules at most one function; the
 * continuation schedules one more.
 */
export async function room(ctx: {
  meta: { getTransactionMetrics(): Promise<TransactionMetrics> };
}): Promise<boolean> {
  const metrics = await ctx.meta.getTransactionMetrics();
  const { bytesRead, bytesWritten, databaseQueries, documentsRead, documentsWritten } = metrics;
  const { functionsScheduled } = metrics;
  return (
    documentsRead.remaining >= 2 &&
    databaseQueries.remaining >= 2 &&
    bytesRead.remaining >= 2 * DOCUMENT &&
    documentsWritten.remaining >= 3 &&
    bytesWritten.remaining >= 2 * DOCUMENT &&
    functionsScheduled.remaining >= 2
  );
}

/**
 * Pagination options for one page as large as this transaction may still read: Convex's
 * remaining documents and bytes, less one document of headroom.
 */
export async function readable(
  ctx: { meta: { getTransactionMetrics(): Promise<TransactionMetrics> } },
  cursor: string | null,
): Promise<{ cursor: string | null; numItems: number; maximumBytesRead: number }> {
  const { documentsRead, bytesRead } = await ctx.meta.getTransactionMetrics();
  return {
    cursor,
    numItems: documentsRead.remaining - 1,
    maximumBytesRead: bytesRead.remaining - DOCUMENT,
  };
}
