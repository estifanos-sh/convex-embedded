import { v } from "convex/values";

import { replicated } from "./_embedded/folders";
import "./calls";
import type { Unreturned } from "../../../../../docs/spec/sync/pages.yaml";

const folder = {
  values: v.record(v.string(), v.union(v.string(), v.id("_storage"))),
  pages: v.array(v.object({ file: v.id("_storage"), caption: v.string() })),
  cover: v.optional(v.object({ file: v.optional(v.id("_storage")) })),
};

/** Row `n` of `run`, its storage ids where its arguments type them. */
export const nest = replicated.mutation({
  args: { run: v.string(), n: v.number(), ...folder },
  handler: async (ctx, { run, n, values, pages, cover }) => {
    await ctx.db.insert("folders", {
      run,
      n,
      values,
      pages,
      ...(cover === undefined ? {} : { cover }),
    });
    return null;
  },
});

/**
 * Row `n` of `run` from arguments that type nothing: only the table's validator says where its
 * storage ids sit, so the device's wait for their uploads cannot be read off the arguments.
 */
export const nestLoose = replicated.mutation({
  args: { run: v.string(), n: v.number(), folder: v.any() },
  handler: async (ctx, { run, n, folder: held }) => {
    await ctx.db.insert("folders", { run, n, ...held });
    return null;
  },
});

/**
 * The rows of `run`, by `n`, each whole with every value it holds at a nested position and what
 * `_storage` holds of it, so a device holds the rows and the files they name ({@link Unreturned}).
 */
export const list = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const rows = await ctx.db
      .query("folders")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
    return await Promise.all(
      rows.map(async (row) => {
        const { values, pages, cover } = row;
        const held: [string, string][] = [
          ...Object.entries(values).map(([key, value]): [string, string] => [
            `values/${key}`,
            value,
          ]),
          ...pages.map(({ file }, at): [string, string] => [`pages/${at}`, file]),
          ...(cover?.file === undefined ? [] : [["cover", cover.file] as [string, string]]),
        ];
        return {
          ...row,
          held: await Promise.all(
            held.map(async ([at, value]) => {
              const id = ctx.db.system.normalizeId("_storage", value);
              const stored = id === null ? null : await ctx.db.system.get("_storage", id);
              return {
                at,
                value,
                file: id,
                sha256: stored?.sha256 ?? null,
                size: stored?.size ?? null,
              };
            }),
          ),
        };
      }),
    );
  },
});

/**
 * Row `n` of `run` holding what `normalizeId` answers for each of `ids`, then for the row it
 * inserts, each keyed by its place and the string `null` for a `null`: the deployment's replay
 * writes its own answers, so the row the deployment holds is what Convex answered for the
 * arguments the device's push carried.
 */
export const normalized = replicated.mutation({
  args: {
    run: v.string(),
    n: v.number(),
    ids: v.array(
      v.object({
        table: v.union(v.literal("_storage"), v.literal("folders"), v.literal("attachments")),
        id: v.string(),
      }),
    ),
  },
  handler: async (ctx, { run, n, ids }) => {
    const row = await ctx.db.insert("folders", { run, n, values: {}, pages: [] });
    const answers = [
      ...ids.map(({ table, id }) =>
        table === "_storage" ? ctx.db.system.normalizeId(table, id) : ctx.db.normalizeId(table, id),
      ),
      ctx.db.normalizeId("folders", row),
    ];
    await ctx.db.patch(row, {
      values: Object.fromEntries(answers.map((answer, at) => [`${at}`, answer ?? "null"])),
    });
    return answers;
  },
});
