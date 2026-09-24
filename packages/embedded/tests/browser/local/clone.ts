import { v } from "convex/values";

import { local } from "../convex/embedded.generated";

const { query } = local;

/** Watched rows in the shapes an application hands across a worker boundary. */
export const first = query({
  args: {},
  returns: v.any(),
  handler: async (ctx) => (await ctx.db.query("documents").collect())[0] ?? null,
});

export const nested = query({
  args: {},
  returns: v.any(),
  handler: async (ctx) =>
    Object.freeze({ rows: Object.freeze(await ctx.db.query("documents").collect()) }),
});

/** Keys an object prototype also names, carried as plain data. */
export const keyed = query({
  args: {},
  returns: v.any(),
  handler: async (ctx) => {
    const titles = (await ctx.db.query("documents").collect()).map((row) => row.title);
    const keys: Record<string, unknown> = {};
    for (const key of ["__proto__", "constructor", "prototype"])
      Object.defineProperty(keys, key, {
        value: titles,
        enumerable: true,
        writable: true,
        configurable: true,
      });
    return keys;
  },
});
