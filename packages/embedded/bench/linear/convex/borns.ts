import { makeFunctionReference } from "convex/server";
import { ConvexError, type GenericId, v } from "convex/values";

import { replicated, revisions } from "./_embedded/borns";

const VALUES = { text: "seed", doc: { items: [{ n: 0 }] }, count: 1 };

const seeded = (run: string, how: string, field: keyof typeof VALUES): Record<string, unknown> =>
  how === "replace"
    ? { run, ...VALUES }
    : how === "omitted"
      ? { run }
      : { run, [field]: VALUES[field] };

const fieldValidator = v.union(v.literal("text"), v.literal("doc"), v.literal("count"));

const inserted = makeFunctionReference<"mutation", { row: unknown }, GenericId<"borns">>(
  "borns:born",
);
const written = makeFunctionReference<
  "mutation",
  { id: GenericId<"borns">; field: string; value: unknown }
>("borns:write");

export const born = replicated.internalMutation({
  args: { row: v.any() },
  handler: async (ctx, { row }) => await ctx.db.insert("borns", row),
});

export const write = replicated.internalMutation({
  args: { id: v.id("borns"), field: v.string(), value: v.any() },
  handler: async (ctx, { id, field, value }) => {
    await ctx.db.patch(id, { [field]: value } as never);
  },
});

export const insert = replicated.mutation({
  args: { run: v.string(), how: v.string(), field: fieldValidator, last: v.any() },
  handler: async (ctx, { run, how, field, last }) => {
    const row = seeded(run, how, field);
    if (how === "alone") return await ctx.db.insert("borns", { ...row, [field]: last } as never);
    const id =
      how === "joined"
        ? await ctx.runMutation(inserted, { row })
        : await ctx.db.insert("borns", row as never);
    if (how === "replace") await ctx.db.replace(id, { ...row, [field]: last } as never);
    else if (how === "nested") await ctx.runMutation(written, { id, field, value: last });
    else
      await ctx.db.patch(id, { ...(how === "mixed" ? { tag: how } : {}), [field]: last } as never);
    return id;
  },
});

const spreadNested = makeFunctionReference<"mutation", { id: GenericId<"borns">; row: unknown }>(
  "borns:spreadIn",
);

/**
 * `row`, a client's object, spread into a `borns` row by `how`: inserted beside `run`, or over row
 * `id` patched, replaced, patched by a nested call, patched unsetting `embedded` (`unset`), or
 * (`back`) replaced by the row as the handler read it, the `forged` check's call.
 */
export const spread = replicated.mutation({
  args: { run: v.string(), how: v.string(), id: v.optional(v.id("borns")), row: v.any() },
  handler: async (ctx, { run, how, id, row }) => {
    if (how === "insert") return await ctx.db.insert("borns", { run, ...row } as never);
    if (id === undefined) throw new ConvexError({ code: "NO_ROW", how });
    if (how === "replace") await ctx.db.replace(id, { run, ...row } as never);
    else if (how === "nested") await ctx.runMutation(spreadNested, { id, row });
    else if (how === "unset") await ctx.db.patch(id, { embedded: undefined } as never);
    else if (how === "back") {
      const held = await ctx.db.get(id);
      if (held === null) throw new ConvexError({ code: "NO_ROW", how });
      const { _id, _creationTime, ...kept } = held;
      await ctx.db.replace(id, kept);
    } else await ctx.db.patch(id, { ...row } as never);
    return id;
  },
});

export const spreadIn = replicated.internalMutation({
  args: { id: v.id("borns"), row: v.any() },
  handler: async (ctx, { id, row }) => {
    await ctx.db.patch(id, { ...row } as never);
  },
});

export const put = replicated.mutation({
  args: { id: v.id("borns"), field: v.string(), value: v.any() },
  handler: async (ctx, { id, field, value }) => {
    await ctx.db.patch(id, { [field]: value } as never);
    return null;
  },
});

const howValidator = v.union(v.literal("patch"), v.literal("replace"));

export const unset = replicated.mutation({
  args: { id: v.id("borns"), field: v.union(fieldValidator, v.literal("tag")), how: howValidator },
  handler: async (ctx, { id, field, how }) => {
    if (how === "replace") await ctx.db.replace(id, { run: (await ctx.db.get(id))?.run ?? "" });
    else await ctx.db.patch(id, { [field]: undefined });
    return null;
  },
});

/** Empties `text`, or removes it where the row's tag says `remove`: a run may decide apart from its device's. */
export const clear = replicated.mutation({
  args: { id: v.id("borns") },
  handler: async (ctx, { id }) => {
    const held = await ctx.db.get(id);
    await ctx.db.patch(id, { text: held?.tag === "remove" ? undefined : "" });
    return null;
  },
});

export const unsetRequired = replicated.mutation({
  args: { id: v.id("notes"), how: howValidator },
  handler: async (ctx, { id, how }) => {
    if (how === "patch") await ctx.db.patch(id, { plain: undefined } as never);
    else {
      const held = await ctx.db.get(id);
      if (held === null) return;
      const { _id, _creationTime, plain: _plain, ...kept } = held;
      await ctx.db.replace(id, kept as never);
    }
  },
});

export const insertUnset = replicated.mutation({
  args: { run: v.string(), field: fieldValidator, how: howValidator, last: v.any() },
  handler: async (ctx, { run, field, how, last }) => {
    const id = await ctx.db.insert("borns", { run, [field]: last } as never);
    if (how === "replace") await ctx.db.replace(id, { run });
    else await ctx.db.patch(id, { [field]: undefined });
    return id;
  },
});

export const row = replicated.query({
  args: { id: v.id("borns") },
  handler: (ctx, { id }) => ctx.db.get(id),
});

/** Types `value` into `id`'s text, refused where its run finds the text removed: a run may decide apart from its device's. */
export const typed = replicated.mutation({
  args: { id: v.id("borns"), value: v.string() },
  handler: async (ctx, { id, value }) => {
    const held = await ctx.db.get(id);
    if (held?.text === undefined) throw new ConvexError({ code: "REMOVED" });
    await ctx.db.patch(id, { text: value });
    return null;
  },
});

/** `id`'s revisions. */
export const history = replicated.query({
  args: { id: v.id("borns") },
  handler: async (ctx, { id }) =>
    await revisions("borns").list(ctx, id, { numItems: 10, cursor: null }),
});

/** Row `id` as a reader who may not see its text while its tag says `hidden` reads it. */
export const shown = replicated.query({
  args: { id: v.id("borns") },
  handler: async (ctx, { id }) => {
    const held = await ctx.db.get(id);
    if (held?.tag !== "hidden") return held;
    const { text: _text, ...seen } = held;
    return seen;
  },
});

/** Row `id` with its text shown in capitals: a handler returning another value at a held field's path. */
export const masked = replicated.query({
  args: { id: v.id("borns") },
  handler: async (ctx, { id }) => {
    const held = await ctx.db.get(id);
    if (held === null || typeof held.text !== "string") return held;
    return { ...held, text: held.text.toUpperCase() };
  },
});

/** `count` rows of `run`, each holding its text `seed`. */
export const seedMany = replicated.mutation({
  args: { run: v.string(), count: v.number() },
  handler: async (ctx, { run, count }) => {
    for (let n = 0; n < count; n += 1) await ctx.db.insert("borns", { run, text: "seed" });
    return null;
  },
});

/** Removes the text of every row of `run`. */
export const unsetAll = replicated.mutation({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const held = await ctx.db
      .query("borns")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
    for (const row of held) await ctx.db.patch(row._id, { text: undefined });
    return null;
  },
});

/** Removes the text of the page of `size` rows of `run` at `cursor`: the cursor after it. */
export const unsetPage = replicated.mutation({
  args: { run: v.string(), cursor: v.union(v.string(), v.null()), size: v.number() },
  handler: async (ctx, { run, cursor, size }) => {
    const page = await ctx.db
      .query("borns")
      .withIndex("by_run", (q) => q.eq("run", run))
      .paginate({ numItems: size, cursor });
    for (const row of page.page) await ctx.db.patch(row._id, { text: undefined });
    return page.isDone ? null : page.continueCursor;
  },
});

export const rows = replicated.query({
  args: { run: v.string() },
  handler: (ctx, { run }) =>
    ctx.db
      .query("borns")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect(),
});

export const pad = replicated.mutation({
  args: { run: v.string(), count: v.number() },
  handler: async (ctx, { run, count }) => {
    for (let n = 0; n < count; n += 1) await ctx.db.insert("spend", { run });
    return null;
  },
});

export const spend = replicated.mutation({
  args: {
    run: v.string(),
    field: fieldValidator,
    last: v.any(),
    left: v.number(),
    bare: v.optional(v.boolean()),
  },
  handler: async (ctx, { run, field, last, left, bare }) => {
    const id = await ctx.db.insert(
      "borns",
      bare === true ? { run } : ({ ...seeded(run, "", field), [field]: last } as never),
    );
    for (let reads = 0; reads < 64; reads += 1) {
      const { documentsRead } = await ctx.meta.getTransactionMetrics();
      const take = Math.min(1024, documentsRead.remaining - left);
      if (take <= 0) break;
      await ctx.db
        .query("spend")
        .withIndex("by_run", (q) => q.eq("run", run))
        .take(take);
    }
    return id;
  },
});

export const experimental_reuseContext = true;
