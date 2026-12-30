import {
  internalMutationGeneric,
  internalQueryGeneric,
  makeFunctionReference,
  mutationGeneric,
  queryGeneric,
} from "convex/server";
import { ConvexError, v } from "convex/values";

import { Large } from "../large";
import { MARKED, marked } from "../marked";
import type { Elsewhere, Raw } from "../../../../../docs/spec/sync/drift.yaml";

const fenced = makeFunctionReference<"mutation", { run: string; count: number }, number>(
  "ceilings:fences",
);

/** The `twice` parity stage's transaction: two hosted runs of `ceilings:fences`, each its own call
 * of the log, fencing the run's first `count` rows of `borns` (docs/spec/fields/log.yaml, Hold). */
export const twice = internalMutationGeneric({
  args: { run: v.string(), count: v.number() },
  handler: async (ctx, args) => {
    await ctx.runMutation(fenced, args);
    await ctx.runMutation(fenced, args);
    return null;
  },
});

/** A note's plain `run`, and its rich text's column when `body` is named ({@link Raw}). */
export const patch = internalMutationGeneric({
  args: { id: v.id("notes"), run: v.string(), body: v.optional(v.string()) },
  handler: async (ctx, { id, run, body }) => {
    await ctx.db.patch(id, body === undefined ? { run } : { run, body: { text: body, marks: [] } });
    return null;
  },
});

/** `mark` added to `kinds` row `id`'s column of `kind`, written beside the devices that hold it
 * ({@link Raw}). */
export const press = internalMutationGeneric({
  args: MARKED,
  handler: async (ctx, { id, ...at }) => {
    const row = await ctx.db.get(id);
    if (row !== null) await ctx.db.patch(id, marked(row as never, at));
    return null;
  },
});

/** `vaults` row `id`'s plain `run` grown by `bytes`, written beside the devices that hold it
 * ({@link Raw}). */
export const vault = internalMutationGeneric({
  args: { id: v.id("vaults"), bytes: v.number() },
  handler: async (ctx, { id, bytes }) => {
    const row = await ctx.db.get(id);
    if (row === null) return null;
    await ctx.db.patch(id, { run: `${String(row.run)}${"g".repeat(bytes)}` });
    return null;
  },
});

/** The column of `adoptions` row `id` that `shape` names, written plainly with its value past half a
 * document (`Large`), which the field adopts whole ({@link Raw}). */
export const large = internalMutationGeneric({
  args: { id: v.id("adoptions"), shape: v.string() },
  handler: async (ctx, { id, shape }) => {
    const large = Large.decode(shape);
    if (large === undefined) return null;
    await ctx.db.patch(id, { [large.column]: large.value });
    return null;
  },
});

/** A note or a memo deleted without the replicated functions ({@link Elsewhere}). */
export const remove = internalMutationGeneric({
  args: { id: v.union(v.id("notes"), v.id("attachments"), v.id("memos")) },
  handler: async (ctx, { id }) => {
    await ctx.db.delete(id);
    return null;
  },
});

export const row = internalQueryGeneric({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => await ctx.db.get(id),
});

export const count = internalQueryGeneric({
  args: { run: v.string() },
  handler: async (ctx, { run }) =>
    (
      await ctx.db
        .query("notes")
        .withIndex("by_run", (q) => q.eq("run", run))
        .collect()
    ).length,
});

const narrowing = makeFunctionReference<"mutation", { run: string; reads: number }>("raw:narrowed");

/** `ceilings:narrowed` as plain Convex runs it: `reads` reads of keys no row holds, each an index
 * range of its own. */
export const narrowed = internalMutationGeneric({
  args: { run: v.string(), reads: v.number() },
  handler: async (ctx, { run, reads }) => {
    for (let n = 0; n < reads; n++)
      await ctx.db
        .query("ceilings")
        .withIndex("by_run", (q) => q.eq("run", `${run}:${n}`))
        .first();
    return null;
  },
});

/** `ceilings:narrow` as plain Convex runs it, the `written` gate's `narrowed` control. */
export const narrow = internalMutationGeneric({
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

/** An `owned` row of `run` written around the replicated builders by no device: the `looked`
 * gate's rows its device never held. */
export const owns = mutationGeneric({
  args: { run: v.string(), n: v.number() },
  handler: async (ctx, { run, n }) => await ctx.db.insert("owned", { owner: "outside", run, n }),
});
/** A sealed `vaults` row of `run` grown by `bytes`, written around the replicated builders with no
 * member: the `looked` gate's vaults no device holds. */
export const vaulted = mutationGeneric({
  args: { run: v.string(), bytes: v.number() },
  handler: async (ctx, { run, bytes }) =>
    await ctx.db.insert("vaults", { run: `${run}${"g".repeat(bytes)}`, kind: "sealed" }),
});
/** A pair written around the replicated builders, so its row carries no pair of the ids it names: the
 * `saved` gate's (docs/spec/storage/ids.md, Unnamed). */
export const paired = mutationGeneric({
  args: { one: v.id("nests"), two: v.id("nests") },
  handler: async (ctx, { one, two }) => await ctx.db.insert("pairs", { one, two }),
});
/** A pair whose row states another row's lineage as its own, as plain code handing `ctx.db` a caller's
 * value stores it. The lineage comes in parts, since a device sends each whole id by its hosted one. */
export const lineaged = mutationGeneric({
  args: { one: v.id("nests"), two: v.id("nests"), kind: v.string(), lineage: v.array(v.string()) },
  handler: async (ctx, { lineage, ...row }) =>
    await ctx.db.insert("pairs", { ...row, embedded: { lineage: lineage.join("|") } }),
});
/** Memo `id`'s row left stating no lineage, or no `embedded` field at all where it is `whole`, as plain
 * code rewriting the row leaves it: the `aliased` gate's. */
export const bared = internalMutationGeneric({
  args: { id: v.id("memos"), whole: v.boolean() },
  handler: async (ctx, { id, whole }) => {
    const row = await ctx.db.get(id);
    if (row === null) return null;
    const { lineage: _, ...embedded } = Object(row.embedded);
    await ctx.db.patch(id, { embedded: whole ? undefined : embedded });
    return null;
  },
});
/** Memo `id` moved into `vault` around the replicated builders: the `repointed` gate's write. */
export const rehouse = internalMutationGeneric({
  args: { id: v.id("memos"), vault: v.id("vaults") },
  handler: async (ctx, { id, vault }) => {
    await ctx.db.patch(id, { vault });
    return null;
  },
});

/** Parent `id`'s `status` around the replicated builders: the `crowded` gate's write, which makes a
 * run that read the parent before it write another row than the device showed. */
export const status = internalMutationGeneric({
  args: { id: v.id("parents"), status: v.string() },
  handler: async (ctx, { id, status }) => {
    await ctx.db.patch(id, { status });
    return null;
  },
});

/** Child `id` filed under `parent` around the replicated builders: the `repointed` gate's write. */
export const reparent = internalMutationGeneric({
  args: { id: v.id("children"), parent: v.id("parents") },
  handler: async (ctx, { id, parent }) => {
    await ctx.db.patch(id, { parent });
    return null;
  },
});

/** Vault `id` duplicated as a sealed one with its members, as an app's "duplicate as private" copies
 * rows by plain `ctx.db`: each copy keeps the `embedded` field of the row it was made of where
 * `whole`: the `misplaced` gate's (docs/spec/runtime/schema.yaml, Reserved). */
export const duplicated = mutationGeneric({
  args: { id: v.id("vaults"), whole: v.boolean() },
  handler: async (ctx, { id, whole }) => {
    const row = await ctx.db.get(id);
    if (row === null) return null;
    const copied = ({ _id, _creationTime, embedded, ...fields }: Record<string, unknown>) =>
      whole && embedded !== undefined ? { ...fields, embedded } : fields;
    const vault = await ctx.db.insert("vaults", { ...copied(row), kind: "sealed" });
    const members = await ctx.db
      .query("vaultMembers")
      .filter((q) => q.eq(q.field("vault"), id))
      .collect();
    for (const member of members) await ctx.db.insert("vaultMembers", { ...copied(member), vault });
    return vault;
  },
});

/** `row`, a client's object, patched over `memo`, a vault or a secret, by a plain Convex mutation that
 * checks nothing: the `forged` and `misplaced` checks' call. */
export const spread = mutationGeneric({
  args: { memo: v.union(v.id("memos"), v.id("vaults"), v.id("secrets")), row: v.any() },
  handler: async (ctx, { memo, row }) => {
    await ctx.db.patch(memo, row);
    return null;
  },
});

/** Row `id`'s record `spent` written around the replicated builders, its keys as given: the
 * `spelled` check's write. */
export const spent = internalMutationGeneric({
  args: { id: v.id("nests"), value: v.any() },
  handler: async (ctx, { id, value }) => {
    await ctx.db.patch(id, { spent: value });
    return null;
  },
});

/** The `swung` check's plain write: the row of `kind` replaced by its own fields, which drops the
 * pairs a replicated write gave it and leaves its fields as they were. */
export const replaced = internalMutationGeneric({
  args: { kind: v.string() },
  handler: async (ctx, { kind }) => {
    const row = await ctx.db
      .query("pairs")
      .filter((q) => q.eq(q.field("kind"), kind))
      .first();
    if (row !== null) await ctx.db.replace(row._id, { one: row.one, two: row.two, kind });
    return null;
  },
});

/** A row naming the two the first pair names, inserted around the replicated builders: the `late`
 * check's write. */
export const renamed = internalMutationGeneric({
  args: { kind: v.string() },
  handler: async (ctx, { kind }) => {
    const pair = await ctx.db.query("pairs").first();
    if (pair !== null) await ctx.db.insert("pairs", { one: pair.one, two: pair.two, kind });
    return null;
  },
});

/** A plain Convex query that throws `data`: the `mismatched` row's. */
export const queried = queryGeneric({
  args: { data: v.any() },
  handler: (_ctx, { data }) => {
    throw new ConvexError(data);
  },
});

/** Whom the deployment runs a call, and a watch, of the `switching` gate as. */
export const who = mutationGeneric({
  args: {},
  handler: async (ctx) => (await ctx.auth.getUserIdentity())?.tokenIdentifier ?? "nobody",
});
export const seen = queryGeneric({
  args: {},
  handler: async (ctx) => (await ctx.auth.getUserIdentity())?.subject ?? "nobody",
});

/** A plain Convex mutation that throws `data`: the `mismatched` row's. */
export const mutated = mutationGeneric({
  args: { data: v.any() },
  handler: (_ctx, { data }) => {
    throw new ConvexError(data);
  },
});
