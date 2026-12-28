import { componentsGeneric, type FunctionReference, makeFunctionReference } from "convex/server";
import { ConvexError, v } from "convex/values";

import { replicated } from "./_embedded/mistakes";
import { both, call, given, large as past, make, noted } from "./mistaken";

/** The function a nested call's mistakes are of. */
export const taken = replicated.mutation({
  args: { n: v.number(), body: v.optional(v.string()) },
  handler: async () => null,
});

/** The query a nested call sends too much. */
export const asked = replicated.query({
  args: { body: v.string() },
  handler: async () => null,
});

/** The query that answers a nested call too much. */
export const large = replicated.query({ args: {}, handler: async () => past() });

/** docs/spec/runtime/schema.yaml, Checked: a literal Convex exports tagged, its sign kept. */
export const literal = replicated.mutation({
  args: { zero: v.literal(-0) },
  handler: async () => null,
});

export const made = replicated.mutation({
  args: { at: v.number(), ...given },
  handler: async (ctx, { at, ...given }) => await make(ctx, at, given),
});

/** Row `at` of `run`, its body what mistake `at` was to the handler that caught it. */
export const tried = replicated.mutation({
  args: { run: v.string(), at: v.number() },
  handler: async (ctx, { run, at }) => {
    const mistaken = `${run}/${at}`;
    const id = await ctx.db.insert("reads", { run: mistaken, n: 0, body: "" });
    await ctx.db.insert("reads", { run: mistaken, n: 1, body: "" });
    const gone = await ctx.db.insert("reads", { run: mistaken, n: 2, body: "" });
    await ctx.db.delete(gone);
    const note = String(await call(ctx, "db.insert", "notes", noted));
    const lost = String(await call(ctx, "db.insert", "notes", noted));
    await call(ctx, "db.delete", lost);
    const body = JSON.stringify(
      await both(ctx, at, "mistakes:made", { run: mistaken, id, gone, note, lost }),
    );
    await ctx.db.insert("reads", { run, n: at, body });
    return body;
  },
});

const later = makeFunctionReference<"mutation", { id: string }>("mistakes:dropped");

/** The row `id` names deleted, or with `scheduled` a job that deletes it, answering the job's id. */
export const dropped = replicated.mutation({
  args: { id: v.string(), scheduled: v.optional(v.boolean()) },
  handler: async (ctx, { id, scheduled }) => {
    if (scheduled) return await ctx.scheduler.runAfter(0, later, { id });
    await call(ctx, "db.delete", id);
    return null;
  },
});

/** The state of the scheduled job `id`. */
export const job = replicated.query({
  args: { id: v.id("_scheduled_functions") },
  handler: async (ctx, { id }) => (await ctx.db.system.get(id))?.state ?? null,
});

const retention: FunctionReference<"mutation", "internal"> =
  componentsGeneric().embedded.rev.retain;

/** Throws where `fails`. */
export const failed = replicated.internalMutation({
  args: { fails: v.boolean() },
  handler: async (_, { fails }) => {
    if (fails) throw new ConvexError("failed");
    return null;
  },
});

/** What `db.system` collects of the component's revisions table, which the application does not have. */
export const componentRead = replicated.query({
  args: {},
  handler: async (ctx) => await call(call(ctx, "db.system.query", "__e_revisions"), "collect"),
});

/** A revision asked to be kept of a row of the component's revisions table. */
export const componentKept = replicated.mutation({
  args: {},
  handler: async (ctx) => {
    await ctx.runMutation(retention, {
      table: "__e_revisions",
      rowId: "row",
      value: { body: "kept" },
      deleted: false,
      origin: "savepoint",
    });
    return null;
  },
});

export const experimental_reuseContext = true;
