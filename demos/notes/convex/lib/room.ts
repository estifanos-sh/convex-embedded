import type { TransactionMetrics } from "convex/server";
import { ConvexError } from "convex/values";

/** Convex's largest document (https://docs.convex.dev/production/state/limits). */
const DOCUMENT = 2 ** 20;

type Measured = { meta: { getTransactionMetrics(): Promise<TransactionMetrics> } };

/**
 * The most one step of a batch spends: the worst is a page's purge (`pages.ts`, `purged`), whose
 * tags query reads the row and the probe past it, whose two deletes each write a fence row beside
 * the row, and whose scheduled sweep writes a `_scheduled_functions` document; a revision's
 * removal and a cursor's next list cost three queries. Each row is at most {@link DOCUMENT}.
 */
const STEP = { queries: 3, read: 3, written: 5, scheduled: 1, bytes: 2 * DOCUMENT };

/** A batch's continuation: one scheduled run, itself a written document. */
const LATER = { written: 1, scheduled: 1 };

/**
 * How many more steps of a batch, each as costly as {@link STEP}, the transaction has room for
 * with its continuation after them, by the headroom Convex reports against its per-transaction
 * limits.
 */
export async function steps(ctx: Measured): Promise<number> {
  const metrics = await ctx.meta.getTransactionMetrics();
  const { bytesRead, bytesWritten, databaseQueries, documentsRead, documentsWritten } = metrics;
  const { functionsScheduled } = metrics;
  return Math.max(
    0,
    Math.min(
      Math.floor(databaseQueries.remaining / STEP.queries),
      Math.floor(documentsRead.remaining / STEP.read),
      Math.floor(bytesRead.remaining / STEP.bytes),
      Math.floor((documentsWritten.remaining - LATER.written) / STEP.written),
      Math.floor(bytesWritten.remaining / STEP.bytes),
      Math.floor((functionsScheduled.remaining - LATER.scheduled) / STEP.scheduled),
    ),
  );
}

/**
 * Whether a batch's transaction has room for one more step and then its continuation: checked
 * before every step and before every query a step opens.
 */
export async function room(ctx: Measured): Promise<boolean> {
  return (await steps(ctx)) >= 1;
}

/**
 * Throws `LARGE` unless the transaction has {@link room} for one more step: a call that must land
 * whole, or not at all, refuses what Convex's per-transaction limits cannot hold, writing nothing.
 */
export async function fits(
  ctx: { meta: { getTransactionMetrics(): Promise<TransactionMetrics> } },
  id: string,
): Promise<void> {
  if (!(await room(ctx))) throw new ConvexError({ code: "LARGE", id });
}
