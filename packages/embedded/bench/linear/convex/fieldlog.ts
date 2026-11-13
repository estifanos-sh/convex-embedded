import {
  makeFunctionReference,
  paginationOptsValidator,
  mutationGeneric,
  queryGeneric,
  type DataModelFromSchemaDefinition,
  type GenericMutationCtx,
  type MutationBuilder,
  type QueryBuilder,
} from "convex/server";
import { ConvexError, v } from "convex/values";

import { components } from "../../../../../demos/notes/convex/_generated/api";
import { Seal } from "../../../src/lib/digest";
import { LIMITS } from "../../../src/lib/limits";
import { Kinds } from "../../../src/server/kinds";
import schema from "./schema";

type Model = DataModelFromSchemaDefinition<typeof schema>;
const mutation: MutationBuilder<Model, "public"> = mutationGeneric;
const query: QueryBuilder<Model, "public"> = queryGeneric;

const SETTLE = "_embedded/transport/_settle:run";
const FOLD = "_embedded/transport/_settle:fold";
const HOUR_MS = 3_600_000;

export const owner = mutation({ args: {}, handler: () => null });

export const row = query({
  args: { id: v.id("notes") },
  handler: (ctx, { id }) => ctx.db.get(id),
});

export const kind = query({
  args: { id: v.id("kinds") },
  handler: (ctx, { id }) => ctx.db.get(id),
});

/** A page of the settles scheduled since `since` still pending or running: Convex keeps finished jobs for days. */
export const busy = query({
  args: { since: v.number(), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { since, paginationOpts }) => {
    const { page, continueCursor, isDone } = await ctx.db.system
      .query("_scheduled_functions")
      .withIndex("by_creation_time", (q) => q.gte("_creationTime", since))
      .paginate(paginationOpts);
    const count = page.filter(
      ({ name, state }) =>
        name.endsWith("_settle.js:run") &&
        (state.kind === "pending" || state.kind === "inProgress"),
    ).length;
    return { count, continueCursor, isDone };
  },
});

const held = async (ctx: GenericMutationCtx<Model>, field: string) => {
  const control = await ctx.runQuery(components.embedded.fields.control, { field });
  const job = await ctx.scheduler.runAfter(
    HOUR_MS,
    makeFunctionReference<"mutation">("fieldlog:owner"),
    {},
  );
  await ctx.runMutation(components.embedded.fields.hand, {
    field,
    term: control?.term ?? 0,
    job,
  });
  return job;
};

export const hold = mutation({
  args: { field: v.string() },
  handler: async (ctx, { field }) => await held(ctx, field),
});

export const release = mutation({
  args: {
    job: v.id("_scheduled_functions"),
    table: v.string(),
    rowId: v.string(),
    field: v.string(),
    ref: v.string(),
  },
  handler: async (ctx, { job, ref }) => {
    await ctx.scheduler.cancel(job);
    await ctx.scheduler.runAfter(0, makeFunctionReference<"mutation">(SETTLE), { ref });
    return null;
  },
});

export const kick = mutation({
  args: { table: v.string(), rowId: v.string(), field: v.string(), ref: v.string() },
  handler: async (ctx, { ref }) => {
    await ctx.scheduler.runAfter(0, makeFunctionReference<"mutation">(SETTLE), { ref });
    return null;
  },
});

/** A fold whose transaction began `spins` iterations before it runs, on the snapshot of its begin. */
export const slow = mutation({
  args: {
    table: v.string(),
    rowId: v.string(),
    field: v.string(),
    ref: v.string(),
    spins: v.number(),
    limit: v.optional(v.number()),
    keep: v.optional(v.boolean()),
  },
  handler: async (ctx, { spins, keep, ref, limit }) => {
    let spun = 0;
    for (let n = 0; n < spins; n += 1) spun = (spun + n) % 7;
    await ctx.runMutation(makeFunctionReference<"mutation">(FOLD), {
      ref,
      ...(limit === undefined ? {} : { limit }),
    });
    return keep === true ? await held(ctx, ref) : spun;
  },
});

export const step = mutation({
  args: { table: v.string(), rowId: v.string(), field: v.string(), ref: v.string() },
  handler: async (ctx, { ref }) =>
    await ctx.runMutation(makeFunctionReference<"mutation">(FOLD), { ref }),
});

export const burn = mutation({
  args: { how: v.string(), run: v.string() },
  handler: async (ctx, { how, run }) => {
    await ctx.db.insert("controlRows", { run, n: -1, body: "nested" });
    if (how === "throw") throw new Error("thrown");
    if (how === "documents")
      for (let n = 0; n < 20_000; n += 1) await ctx.db.insert("controlRows", { run, n, body: "" });
    if (how === "bytes") {
      const body = "x".repeat(900_000);
      for (let n = 0; n < 25; n += 1) await ctx.db.insert("controlRows", { run, n, body });
    }
    if (how === "document")
      await ctx.db.insert("controlRows", { run, n: 0, body: "x".repeat(1_100_000) });
    if (how === "reads") for (let n = 0; n < 5; n += 1) await ctx.db.query("controlRows").collect();
    if (how === "time") {
      let spun = 0;
      for (let n = 0; n < 40_000_000_000; n += 1) spun = (spun + n) % 7;
      return spun;
    }
    return 0;
  },
});

export const probe = mutation({
  args: {
    how: v.string(),
    run: v.string(),
    limited: v.optional(v.boolean()),
  },
  handler: async (ctx, { how, run, limited }) => {
    let caught: string | null = null;
    try {
      await ctx.runMutation(
        makeFunctionReference<"mutation">("fieldlog:burn"),
        { how, run },
        limited === true ? { transactionLimits: { documentsWritten: 16, documentsRead: 16 } } : {},
      );
    } catch (error) {
      caught = error instanceof Error ? error.message.slice(0, 200) : String(error);
    }
    await ctx.db.insert("controlRows", { run, n: -2, body: "outer" });
    return caught;
  },
});

export const probed = query({
  args: { run: v.string() },
  handler: async (ctx, { run }) =>
    (
      await ctx.db
        .query("controlRows")
        .withIndex("by_run", (q) => q.eq("run", run))
        .take(40)
    ).map(({ n, body }) => [n, body.length]),
});

export const outside = mutation({
  args: { id: v.id("notes"), plain: v.optional(v.string()), run: v.optional(v.string()) },
  handler: async (ctx, { id, ...fields }) => {
    await ctx.db.patch(id, fields);
    return null;
  },
});

export const outsideKind = mutation({
  args: { id: v.id("kinds"), fields: v.any() },
  handler: async (ctx, { id, fields }) => {
    await ctx.db.patch(id, fields);
    return null;
  },
});

export const outsideUnset = mutation({
  args: { id: v.id("borns"), field: v.union(v.literal("text"), v.literal("count")) },
  handler: async (ctx, { id, field }) => {
    await ctx.db.patch(id, { [field]: undefined });
    return null;
  },
});

export const outsideDelete = mutation({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => {
    await ctx.db.delete(id);
    return null;
  },
});

/** The minted lineages a field's log places, as the component renders the log for its ids. */
export const minted = query({
  args: { table: v.string(), field: v.string(), ref: v.string() },
  handler: async (ctx, { table, field, ref }) => {
    const definition = schema.analysis.storeSchema.tables
      .find(({ name }) => name === table)
      ?.mergeFields?.find((held) => held.field === field);
    if (definition === undefined) throw new ConvexError({ unmerged: `${table}.${field}` });
    const { named } = await ctx.runQuery(components.embedded.fields.pairs, {
      field: ref,
      kind: Kinds.of(definition),
      rows: [],
      heads: [],
    });
    return named.map(({ lineage }) => lineage).sort();
  },
});

export const control = query({
  args: { field: v.string() },
  handler: (ctx, { field }) => ctx.runQuery(components.embedded.fields.control, { field }),
});

export const digest = query({
  args: { field: v.string() },
  handler: (ctx, { field }) => ctx.runQuery(components.embedded.fields.digest, { field }),
});

export const collected = query({
  args: { field: v.string() },
  handler: async (ctx, { field }) =>
    (await ctx.runQuery(components.embedded.fields.control, { field })) === null,
});

export const ran = mutation({
  args: { run: v.string(), n: v.number(), at: v.number() },
  handler: async (ctx, { run, n, at }) => {
    await ctx.db.insert("controlRows", { run, n, body: String(Date.now() - at) });
    return null;
  },
});

/** A job an application schedules: what it reads of its own delay stands in `controlRows`. */
export const stamp = mutation({
  args: { run: v.string(), n: v.number(), at: v.number() },
  handler: async (ctx, args) => {
    await ctx.scheduler.runAfter(0, makeFunctionReference<"mutation">("fieldlog:ran"), args);
    return null;
  },
});

/** The job documents Convex holds, and their bytes. */
/** A page of every scheduled job's count and bytes, read a page at a time under Convex's read limit. */
export const jobs = query({
  args: { paginationOpts: paginationOptsValidator },
  handler: async (ctx, { paginationOpts }) => {
    const { page, continueCursor, isDone } = await ctx.db.system
      .query("_scheduled_functions")
      .paginate(paginationOpts);
    return {
      count: page.length,
      bytes: page.reduce((sum, job) => sum + JSON.stringify(job).length, 0),
      continueCursor,
      isDone,
    };
  },
});

/** Whether a view of nothing stands below the field's floor: the floor has moved. */
export const below = query({
  args: { field: v.string() },
  handler: async (ctx, { field }) =>
    (
      await ctx.runQuery(components.embedded.fields.view, {
        entered: true,
        fields: [{ field, kind: { kind: "text" }, after: new ArrayBuffer(0) }],
        inserting: [],
      })
    ).fields[0]?.below === true,
});

/** A field's view at `after` past `tail`, as a push's call reads it. */
export const view = query({
  args: { field: v.string(), kind: v.any(), after: v.bytes(), tail: v.optional(v.any()) },
  handler: async (ctx, args) =>
    (
      await ctx.runQuery(components.embedded.fields.view, {
        entered: true,
        fields: [args],
        inserting: [],
      })
    ).fields[0],
});

/** A field's log past `cursor`, one tail as a `rows` read's follow reads it, bound by `upTo`. */
export const tail = query({
  args: { field: v.string(), cursor: v.any(), upTo: v.optional(v.int64()) },
  handler: async (ctx, { field, cursor, upTo }) => {
    const [read] = await ctx.runQuery(components.embedded.fields.tails, {
      fields: [{ field, cursor, ...(upTo === undefined ? {} : { upTo }) }],
      room: {
        bytes: LIMITS.pageBytesRead,
        documents: LIMITS.pageDocumentsRead,
        ranges: LIMITS.pageIndexRanges,
      },
    });
    return read ?? null;
  },
});

export const grant = mutation({
  args: { field: v.string() },
  handler: async (ctx, { field }) => {
    const upTo = ctx.meta.getSnapshotTs();
    const { caps } = await ctx.runQuery(components.embedded.rows.span, {});
    const cap = Seal.cap(Seal.hasher(new Uint8Array(caps)), undefined, field, upTo);
    return { cap, upTo };
  },
});

export const lagging = mutation({
  args: { field: v.string(), kind: v.any() },
  handler: async (ctx, { field, kind }) => {
    const seen = await ctx.runQuery(components.embedded.fields.digest, { field });
    const before = await ctx.runQuery(components.embedded.fields.control, { field });
    if (seen === null || before === null) throw new ConvexError({ behind: false });
    const answer = await ctx.runMutation(components.embedded.fields.fold, {
      field,
      kind,
      seen,
      held: { heads: [] },
    });
    throw new ConvexError({ behind: answer.more || answer.term !== before.term });
  },
});

const SPIN = 100_000_000;

export const late = mutation({
  args: { table: v.string(), rowId: v.string(), field: v.string(), ref: v.string() },
  handler: async (ctx, named) => {
    const before = await ctx.runQuery(components.embedded.fields.control, { field: named.ref });
    let spun = 0;
    for (let n = 0; n < SPIN; n += 1) spun = (spun + n) % 7;
    const answer: { more: boolean } = await ctx.runMutation(
      makeFunctionReference<"mutation">("_embedded/transport/_settle:fold"),
      named,
    );
    return { job: before?.job ?? null, more: answer.more, spun };
  },
});
