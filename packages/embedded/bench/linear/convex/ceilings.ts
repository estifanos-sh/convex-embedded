import { makeFunctionReference, type QueryMeta } from "convex/server";
import { ConvexError, type GenericId, v } from "convex/values";

import { replicated, revisions } from "./_embedded/ceilings";
import { components } from "../../../../../demos/notes/convex/_generated/api";
import { LIMITS } from "../../../src/lib/limits";

// The `ceiling` check (`bench/ceiling.ts`): a replicated mutation whose inserts bring its record's
// replay to a Convex limit.

/**
 * `rows` rows of the run, each a body of `bytes` characters but the last, of `last`. A `dry` run
 * throws once every insert is in, so it writes nothing and says only that the run fit.
 */
export const fill = replicated.mutation({
  args: {
    run: v.string(),
    rows: v.number(),
    bytes: v.number(),
    last: v.number(),
    dry: v.boolean(),
  },
  handler: async (ctx, { run, rows, bytes, last, dry }) => {
    for (let n = 0; n < rows; n++)
      await ctx.db.insert("ceilings", { run, n, body: "a".repeat(n === rows - 1 ? last : bytes) });
    if (dry) throw new ConvexError("fits");
    return null;
  },
});

const history = revisions("nests");
const lineaged = revisions("children");

const written = makeFunctionReference<"mutation", { id: GenericId<"nests">; body: string }>(
  "ceilings:write",
);

export const write = replicated.internalMutation({
  args: { id: v.id("nests"), body: v.string() },
  handler: async (ctx, { id, body }) => {
    await ctx.db.patch(id, { body });
  },
});

const spending = async (ctx: { meta: QueryMeta }) => {
  const { used, remaining } = (await ctx.meta.getTransactionMetrics()).databaseQueries;
  return { queries: used, predicted: LIMITS.indexRanges - used - remaining };
};

/**
 * The run's first `calls` texts each written by a nested call, then checkpointed when `checkpoints`;
 * a `dry` run throws what it read and spent, writing nothing, and any other answers it.
 */
export const saves = replicated.mutation({
  args: { run: v.string(), calls: v.number(), checkpoints: v.boolean(), dry: v.boolean() },
  handler: async (ctx, { run, calls, checkpoints, dry }) => {
    const rows = await ctx.db
      .query("nests")
      .withIndex("by_run", (q) => q.eq("run", run))
      .take(calls);
    for (const row of rows) await ctx.runMutation(written, { id: row._id, body: `${row.body}!` });
    if (checkpoints) for (const row of rows) await history.create(ctx, row._id);
    const spent = await spending(ctx);
    if (dry) throw new ConvexError(`fits ${rows.length} ${JSON.stringify(spent)}`);
    const first = rows[0];
    if (first !== undefined) await ctx.db.patch(first._id, { spent });
    return spent;
  },
});

/**
 * The run's first row retained, written by a nested call, then `reads` reads of keys no row
 * holds, and retained again: the record's last call is the component's, after its join holds the
 * checkpoint it takes; with `tail` `"write"`, written again by a nested call instead, whose
 * transport's context the build counts past a call's load. A `dry` run throws what it spent,
 * writing nothing.
 */
export const ends = replicated.mutation({
  args: {
    run: v.string(),
    reads: v.number(),
    dry: v.boolean(),
    tail: v.optional(v.literal("write")),
  },
  handler: async (ctx, { run, reads, dry, tail }) => {
    const row = await ctx.db
      .query("nests")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", 0))
      .unique();
    if (row === null) throw new ConvexError("the run holds no first row");
    await history.create(ctx, row._id);
    await ctx.runMutation(written, { id: row._id, body: `${row.body}!` });
    for (let n = 0; n < reads; n++)
      await ctx.db
        .query("ceilings")
        .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
        .first();
    if (tail === "write") await ctx.runMutation(written, { id: row._id, body: `${row.body}?` });
    else await history.create(ctx, row._id);
    const spent = await spending(ctx);
    if (dry) throw new ConvexError(`fits ${reads} ${JSON.stringify(spent)}`);
    await ctx.db.patch(row._id, { spent });
    return spent;
  },
});

/**
 * The run's first row read, `reads` reads of keys no row holds, then the row written by the record
 * itself, its text when `text` and its plain column, with the reads and the index ranges its
 * transaction's metrics left after them: a record its push replays, never forwards, so the device's
 * run and the deployment's replay each write what their metrics showed the handler
 * (docs/spec/runtime/limits/transactions.yaml, Replay). A `dry` run throws once it wrote, so it
 * writes nothing and says only that the run fit.
 */
export const spends = replicated.mutation({
  args: { run: v.string(), reads: v.number(), dry: v.boolean(), text: v.boolean() },
  handler: async (ctx, { run, reads, dry, text }) => {
    const row = await ctx.db
      .query("nests")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", 0))
      .unique();
    if (row === null) throw new ConvexError("the run holds no first row");
    for (let n = 0; n < reads; n++)
      await ctx.db
        .query("ceilings")
        .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
        .first();
    const { remaining } = (await ctx.meta.getTransactionMetrics()).databaseQueries;
    const spent = { reads, remaining };
    await ctx.db.patch(row._id, text ? { body: `${row.body}!`, spent } : { spent });
    if (dry) throw new ConvexError(`fits ${reads}`);
    return remaining;
  },
});

const narrowing = makeFunctionReference<"mutation", { run: string; reads: number }>(
  "ceilings:narrowed",
);

/** `reads` reads of keys no row holds. */
export const narrowed = replicated.internalMutation({
  args: { run: v.string(), reads: v.number() },
  handler: async (ctx, { run, reads }) => {
    for (let n = 0; n < reads; n++)
      await ctx.db
        .query("ceilings")
        .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
        .first();
  },
});

/**
 * A row of the run inserted, then `narrowed` reading `reads` index ranges in a nested call handed
 * `ranges` of them, which its start spends inside: the `written` gate's `narrowed` op.
 */
export const narrow = replicated.mutation({
  args: { run: v.string(), reads: v.number(), ranges: v.number() },
  handler: async (ctx, { run, reads, ranges }) => {
    await ctx.db.insert("ceilings", { run, n: -1, body: "" });
    await ctx.runMutation(
      narrowing,
      { run, reads },
      { transactionLimits: { databaseQueries: ranges } },
    );
    return null;
  },
});

const wrote = makeFunctionReference<
  "mutation",
  { id: GenericId<"nests">; body: string; fields: number }
>("ceilings:texts");

export const texts = replicated.internalMutation({
  args: { id: v.id("nests"), body: v.string(), fields: v.number() },
  handler: async (ctx, { id, body, fields }) => {
    await ctx.db.patch(
      id,
      fields === 1 ? { body } : { body, second: `${body}2`, third: `${body}3` },
    );
  },
});

/** The run's first `calls` rows, each a nested call writing `fields` of their texts, 1 or 3. */
export const trio = replicated.mutation({
  args: { run: v.string(), calls: v.number(), fields: v.number() },
  handler: async (ctx, { run, calls, fields }) => {
    const rows = await ctx.db
      .query("nests")
      .withIndex("by_run", (q) => q.eq("run", run))
      .take(calls);
    for (const row of rows)
      await ctx.runMutation(wrote, { id: row._id, body: `${row.body}!`, fields });
    const spent = await spending(ctx);
    const first = rows[0];
    if (first !== undefined) await ctx.db.patch(first._id, { spent });
    return spent;
  },
});

/** `rows` rows of the run holding every kind, each field's first record the insert's own. */
export const sorts = replicated.mutation({
  args: { run: v.string(), rows: v.number() },
  handler: async (ctx, { run, rows }) => {
    for (let n = 0; n < rows; n++)
      await ctx.db.insert("kinds", {
        run,
        text: "t",
        rich: { text: "r", marks: [] },
        count: 1,
        set: [n],
        order: [],
        map: { a: n, tags: [n] },
        nested: { list: [{ n, v: n }], cell: "c", title: "t", tally: 1 },
        page: { title: { text: "p", marks: [] } },
      });
    return null;
  },
});

const mixing = makeFunctionReference<
  "mutation",
  { id: GenericId<"kinds">; fields: string[]; salt: number; width: number }
>("ceilings:mixed");

/**
 * The row's `fields` each written as its kind writes: `mixes`' nested call. `deep2` appends to
 * `deep` an item holding `width` items of its own, and `deep3` one whose `width` items each hold
 * `width` more.
 */
export const mixed = replicated.internalMutation({
  args: { id: v.id("kinds"), fields: v.array(v.string()), salt: v.number(), width: v.number() },
  handler: async (ctx, { id, fields, salt, width }) => {
    const row = await ctx.db.get(id);
    if (row === null) throw new ConvexError(`no kinds row ${id}`);
    const has = (field: string) => fields.includes(field);
    const span = Array.from({ length: width }, (_, n) => n);
    const deep = has("deep2") || has("deep3");
    await ctx.db.patch(id, {
      ...(deep
        ? {
            deep: {
              items: [
                ...(row.deep?.items ?? []),
                {
                  n: salt,
                  inner: span.map((n) => ({
                    n,
                    ...(has("deep3") ? { leaf: span.map((m) => ({ n: m })) } : {}),
                  })),
                },
              ],
            },
          }
        : {}),
      ...(has("text") ? { text: `${row.text}!` } : {}),
      ...(has("rich") ? { rich: { text: `${row.rich.text}!`, marks: [] } } : {}),
      ...(has("count") ? { count: row.count + 1 } : {}),
      ...(has("set") ? { set: [...row.set, 1000 + salt] } : {}),
      ...(has("map") ? { map: { ...row.map, b: salt, score: salt } } : {}),
      ...(has("nested")
        ? {
            nested: {
              ...row.nested,
              list: [...(row.nested.list ?? []), { n: salt, v: salt }],
              cell: `c${salt}`,
            },
          }
        : {}),
      ...(has("page")
        ? { page: { ...row.page, title: { text: `${row.page.title?.text ?? ""}!`, marks: [] } } }
        : {}),
    });
  },
});

/**
 * The first `calls` rows of the `kinds` run, each a nested call writing `fields` of them; what the
 * run spent written to the `run` of `nests`' first row.
 */
export const mixes = replicated.mutation({
  args: {
    run: v.string(),
    kinds: v.string(),
    calls: v.number(),
    fields: v.array(v.string()),
    width: v.optional(v.number()),
  },
  handler: async (ctx, { run, kinds, calls, fields, width }) => {
    const rows = await ctx.db
      .query("kinds")
      .withIndex("by_run", (q) => q.eq("run", kinds))
      .take(calls);
    for (const [salt, row] of rows.entries())
      await ctx.runMutation(mixing, { id: row._id, fields, salt, width: width ?? 1 });
    const spent = await spending(ctx);
    const first = await ctx.db
      .query("nests")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", 0))
      .unique();
    if (first !== null) await ctx.db.patch(first._id, { spent });
    return spent;
  },
});

const revised = makeFunctionReference<"mutation", { id: GenericId<"nests"> }, string>(
  "ceilings:revise",
);

/** The row's revision, made by a nested call: `keeps`' `shared` shape. */
export const revise = replicated.internalMutation({
  args: { id: v.id("nests") },
  handler: async (ctx, { id }) => (await history.create(ctx, id)).revId,
});

const failed = makeFunctionReference<"mutation", { id: GenericId<"nests"> }>("ceilings:fails");
const peeked = makeFunctionReference<"query", { id: GenericId<"nests"> }>("ceilings:peek");

/** Reads the row, then throws: a nested call the caller catches, its reads rolled back. */
export const fails = replicated.internalMutation({
  args: { id: v.id("nests") },
  handler: async (ctx, { id }) => {
    await ctx.db.get(id);
    throw new ConvexError("rolled back");
  },
});

/** The row, read by a nested query. */
export const peek = replicated.query({
  args: { id: v.id("nests") },
  handler: async (ctx, { id }) => await ctx.db.get(id),
});

/** `count` parents of the run from `n` = `from`, which `keeps` rows name in its `owned` shape. */
export const own = replicated.mutation({
  args: { run: v.string(), from: v.number(), count: v.number() },
  handler: async (ctx, { run, from, count }) => {
    for (let n = from; n < from + count; n++)
      await ctx.db.insert("parents", { run, n, status: "owner" });
    return null;
  },
});

/** The run's parents, which a device watches so `keeps` reads every one in its `owned` shape. */
export const owners = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) =>
    await ctx.db
      .query("parents")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect(),
});

/**
 * The revision of each of the run's first rows that `revIds` names, in order: a device watching
 * it holds each whole (docs/spec/mutations/revisions.yaml, Replicas), so its run of `keeps`'
 * `restore` restores them itself rather than sending the call hosted.
 */
export const kept = replicated.query({
  args: { run: v.string(), revIds: v.array(v.string()) },
  handler: async (ctx, { run, revIds }) => {
    const rows = await ctx.db
      .query("nests")
      .withIndex("by_run", (q) => q.eq("run", run))
      .take(revIds.length);
    const held = [];
    for (const [at, row] of rows.entries()) {
      const revId = revIds[at];
      if (revId !== undefined) held.push(await history.get(ctx, row._id, revId));
    }
    return held;
  },
});

/**
 * `calls` checkpoints, each after a nested call wrote its row: of rows the record inserts
 * (`inserted`), of the run's rows (`create`, answering each revision's id), or each the run's row
 * restored to `revIds`' revision of it (`restore`), which retains the row it displaces, or each
 * the run's row as it stood, retained by the component's `rev.retain` alone (`retain`). The
 * shapes besides: each row checkpointed before its write, the first nested call the
 * component's (`first`), its revisions listed (`listed`), a checkpoint made and removed
 * (`removed`), read again after a nested call read it and threw (`caught`), after a nested
 * query read it (`peeked`), of the run's rows each naming a parent of its own (`owned`), each
 * naming the run's first parent and checkpointed by a nested call (`shared`), of a child the
 * record inserts naming a parent it inserted before (`parented`), or of the run's first row again
 * after each patch of it (`moved`).
 */
export const keeps = replicated.mutation({
  args: {
    run: v.string(),
    calls: v.number(),
    mode: v.union(
      v.literal("inserted"),
      v.literal("create"),
      v.literal("restore"),
      v.literal("retain"),
      v.literal("first"),
      v.literal("listed"),
      v.literal("removed"),
      v.literal("caught"),
      v.literal("peeked"),
      v.literal("owned"),
      v.literal("shared"),
      v.literal("parented"),
      v.literal("moved"),
    ),
    revIds: v.array(v.string()),
  },
  handler: async (ctx, { run, calls, mode, revIds }) => {
    const made: string[] = [];
    if (mode === "inserted")
      for (let n = 0; n < calls; n++) {
        const id = await ctx.db.insert("nests", { run: `${run}-kept`, n, body: "k" });
        await ctx.runMutation(written, { id, body: "k!" });
        await history.create(ctx, id);
      }
    else if (mode === "parented")
      for (let n = 0; n < calls; n++) {
        const parent = await ctx.db.insert("parents", { run: `${run}-kept`, n, status: "kept" });
        const child = await ctx.db.insert("children", { run: `${run}-kept`, parent, body: "k" });
        made.push((await lineaged.create(ctx, child)).revId);
      }
    else {
      const rows = await ctx.db
        .query("nests")
        .withIndex("by_run", (q) => q.eq("run", run))
        .take(calls);
      const owners =
        mode === "owned" || mode === "shared"
          ? await ctx.db
              .query("parents")
              .withIndex("by_run", (q) => q.eq("run", run))
              .take(mode === "owned" ? calls : 1)
          : [];
      for (const [at, row] of rows.entries()) {
        if (mode === "moved" && rows[0] !== undefined) {
          await ctx.db.patch(rows[0]._id, { spent: at });
          made.push((await history.create(ctx, rows[0]._id)).revId);
          continue;
        }
        if (mode === "shared" && owners[0] !== undefined) {
          await ctx.db.patch(row._id, { owner: owners[0]._id });
          made.push(await ctx.runMutation(revised, { id: row._id }));
          continue;
        }
        const owner = owners[at];
        if (owner !== undefined) {
          await ctx.db.patch(row._id, { owner: owner._id });
          made.push((await history.create(ctx, row._id)).revId);
          continue;
        }
        if (mode === "first") {
          made.push((await history.create(ctx, row._id)).revId);
          await ctx.runMutation(written, { id: row._id, body: `${row.body}?` });
          continue;
        }
        if (mode === "caught") {
          await ctx.runMutation(failed, { id: row._id }).catch(() => null);
          await ctx.db.get(row._id);
          continue;
        }
        if (mode === "peeked") {
          await ctx.runQuery(peeked, { id: row._id });
          await ctx.db.get(row._id);
          continue;
        }
        await ctx.runMutation(written, { id: row._id, body: `${row.body}?` });
        if (mode === "listed") {
          await history.list(ctx, row._id, { numItems: 2, cursor: null });
          continue;
        }
        if (mode === "removed") {
          const { revId } = await history.create(ctx, row._id);
          await ctx.runMutation(written, { id: row._id, body: `${row.body}!` });
          await history.remove(ctx, row._id, revId);
          continue;
        }
        const revId = revIds[at];
        if (mode === "restore" && revId !== undefined) await history.restore(ctx, row._id, revId);
        else if (mode === "retain") {
          const { _id, _creationTime, ...value } = row;
          const retained = await ctx.runMutation(components.embedded.rev.retain, {
            table: "nests",
            rowId: _id,
            value,
            deleted: false,
            origin: "savepoint",
          });
          made.push(retained.revId);
        } else made.push((await history.create(ctx, row._id)).revId);
      }
    }
    const spent = await spending(ctx);
    const first = await ctx.db
      .query("nests")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", 0))
      .unique();
    if (first !== null) await ctx.db.patch(first._id, { spent });
    return { ...spent, revIds: made };
  },
});

/** The `parity` stage's patches: the run's first `count` rows, each body written again. */
export const patch = replicated.mutation({
  args: { run: v.string(), count: v.number() },
  handler: async (ctx, { run, count }) => {
    const rows = await ctx.db
      .query("ceilings")
      .withIndex("by_run", (q) => q.eq("run", run))
      .take(count);
    for (const row of rows) await ctx.db.patch(row._id, { body: `${row.body}!` });
    return rows.length;
  },
});

/** The `parity` stage's held rows: the run's first `count` rows, which a device watching it holds. */
export const rows = replicated.query({
  args: { run: v.string(), count: v.number() },
  handler: async (ctx, { run, count }) =>
    await ctx.db
      .query("ceilings")
      .withIndex("by_run", (q) => q.eq("run", run))
      .take(count),
});

/** The `parity` stage's read: every row of the run, outside paginate. */
export const all = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) =>
    (
      await ctx.db
        .query("ceilings")
        .withIndex("by_run", (q) => q.eq("run", run))
        .collect()
    ).length,
});

/** The `parity` stage's join: the run's first `count` rows, each read again by id. */
export const joined = replicated.query({
  args: { run: v.string(), count: v.number() },
  handler: async (ctx, { run, count }) => {
    const rows = await ctx.db
      .query("ceilings")
      .withIndex("by_run", (q) => q.eq("run", run))
      .take(count);
    let found = 0;
    for (const row of rows) if ((await ctx.db.get(row._id)) !== null) found += 1;
    return found;
  },
});

/** The `fences` stage's rows: `rows` rows of `borns`, the run's, each naming no collaborative field. */
export const bare = replicated.mutation({
  args: { run: v.string(), rows: v.number() },
  handler: async (ctx, { run, rows }) => {
    for (let n = 0; n < rows; n++) await ctx.db.insert("borns", { run });
    return null;
  },
});

/** The `fences` stage's held rows: the run's first `count` rows of `borns`. */
export const fenced = replicated.query({
  args: { run: v.string(), count: v.number() },
  handler: async (ctx, { run, count }) =>
    await ctx.db
      .query("borns")
      .withIndex("by_run", (q) => q.eq("run", run))
      .take(count),
});

/**
 * The `fences` stage's patches: the run's first `count` rows of `borns`, a table with
 * collaborative fields, each written plainly to a tag it did not hold, so the record's log inserts
 * each row's fence (docs/spec/fields/log.yaml, Hold).
 */
export const fences = replicated.mutation({
  args: { run: v.string(), count: v.number() },
  handler: async (ctx, { run, count }) => {
    const rows = await ctx.db
      .query("borns")
      .withIndex("by_run", (q) => q.eq("run", run))
      .take(count);
    for (const row of rows)
      await ctx.db.patch(row._id, { tag: row.tag === "fenced" ? "refenced" : "fenced" });
    return rows.length;
  },
});

export const experimental_reuseContext = true;
