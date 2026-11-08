import { mutationGeneric } from "convex/server";
import { v } from "convex/values";

import { components } from "../../../../../demos/notes/convex/_generated/api";

/**
 * The index ranges the component's `protocol.flush` spends on a join it does not open, flushing
 * `rows` rows, `values` values and `effects` effects, the second time the same are flushed.
 */
export const flushed = mutationGeneric({
  args: { rows: v.number(), values: v.number(), effects: v.number() },
  handler: async (ctx, { rows, values, effects }) => {
    const flush = {
      rows: Array.from({ length: rows }, (_, at) => ({
        table: "flushed",
        rowId: String(at),
        inserted: false,
        plain: false,
        order: at,
      })),
      values: Array.from({ length: values }, (_, at) => ({
        table: "flushed",
        rowId: String(at),
        field: "text",
        order: at,
        value: "x",
      })),
      stamp: 1,
      effects: Array.from({ length: effects }, (_, at) => ({
        kind: "named" as const,
        ordinal: at,
        id: String(at),
        checkpoint: at,
      })),
    };
    const id = await ctx.runMutation(components.embedded.protocol.flush, {
      id: undefined,
      replayed: false,
      flush,
    });
    const before = (await ctx.meta.getTransactionMetrics()).databaseQueries.used;
    await ctx.runMutation(components.embedded.protocol.flush, {
      id,
      replayed: false,
      flush: { ...flush, stamp: 2 },
    });
    return (await ctx.meta.getTransactionMetrics()).databaseQueries.used - before;
  },
});
