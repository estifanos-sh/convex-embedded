import { mutationGeneric, queryGeneric } from "convex/server";
import { v } from "convex/values";

import { components } from "../../../../../demos/notes/convex/_generated/api";

const { protocol } = components.embedded;

export const flush = mutationGeneric({
  args: { id: v.optional(v.string()), from: v.number(), count: v.number(), bytes: v.number() },
  handler: async (ctx, { id, from, count, bytes }) =>
    await ctx.runMutation(protocol.flush, {
      id,
      replayed: false,
      flush: {
        rows: [],
        values: Array.from({ length: count }, (_, at) => ({
          table: "joinbytes",
          rowId: String(from + at),
          field: "text",
          order: from + at,
          value: "x".repeat(bytes),
        })),
        stamp: 1,
        effects: [],
      },
    }),
});

export const heads = queryGeneric({
  args: { id: v.string(), rows: v.number() },
  handler: async (ctx, { id, rows }) => {
    const out = await ctx.runQuery(protocol.heads, {
      id: id,
      rows: Array.from({ length: rows }, (_, at) => ({
        table: "joinbytes",
        rowId: String(at),
        held: [],
      })),
    });
    return {
      heads: out.length,
      carried: out.filter(({ value }) => value !== undefined).length,
      ids: out.filter(({ value }) => value === undefined).map(({ id: head }) => head),
    };
  },
});

export const values = queryGeneric({
  args: { id: v.string(), ids: v.array(v.string()) },
  handler: async (ctx, { id, ids }) =>
    (await ctx.runQuery(protocol.values, { id: id, ids: ids })).length,
});

export const leave = mutationGeneric({
  args: { id: v.string() },
  handler: async (ctx, { id }) => {
    await ctx.runMutation(protocol.leave, { id: id });
    return null;
  },
});
