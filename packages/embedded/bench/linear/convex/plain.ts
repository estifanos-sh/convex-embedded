import { internalMutationGeneric, makeFunctionReference, mutationGeneric } from "convex/server";
import { ConvexError, type GenericId, v } from "convex/values";

/** A plain Convex paper of `run`, the `inserts` check's control for `papers:create`. */
export const create = mutationGeneric({
  args: { run: v.string() },
  handler: async (ctx, { run }) => await ctx.db.insert("plainPapers", { run, blocks: [] }),
});

export const spoil = mutationGeneric({
  args: { paper: v.id("plainPapers") },
  handler: async (ctx, { paper }) => {
    await ctx.db.patch(paper, { run: "spoiled" });
    throw new Error("spoiled");
  },
});

export const write = mutationGeneric({
  args: { paper: v.id("plainPapers"), run: v.string() },
  handler: async (ctx, { paper, run }) => {
    await ctx.db.patch(paper, { run });
  },
});

/** A plain Convex write of `kinds:edit`'s shape: a read, a caught nested throw, a nested write. */
export const edit = mutationGeneric({
  args: { paper: v.id("plainPapers"), run: v.string() },
  handler: async (ctx, { paper, run }) => {
    await ctx.db.get(paper);
    try {
      await ctx.runMutation(makeFunctionReference<"mutation">("plain:spoil"), { paper });
    } catch (error) {
      if (!String(error).includes("spoiled")) throw error;
    }
    await ctx.runMutation(makeFunctionReference<"mutation">("plain:write"), { paper, run });
    return await ctx.db.get(paper);
  },
});

/** A plain Convex block after `after`, the `inserts` check's control for `papers:insert`. */
export const insert = mutationGeneric({
  args: {
    paper: v.id("plainPapers"),
    after: v.union(v.id("plainBlocks"), v.null()),
    text: v.string(),
  },
  handler: async (ctx, { paper, after, text }) => {
    const found = await ctx.db.get(paper);
    if (found === null) throw new ConvexError({ code: "NOT_FOUND", id: paper });
    const id = await ctx.db.insert("plainBlocks", { paper, text });
    const blocks = Array.isArray(found.blocks) ? [...found.blocks] : [];
    blocks.splice(after === null ? 0 : blocks.indexOf(after) + 1, 0, id);
    await ctx.db.patch(paper, { blocks });
    return id;
  },
});

const writing = makeFunctionReference<"mutation", { id: GenericId<"controlRows">; body: string }>(
  "plain:written",
);
const setting = makeFunctionReference<"mutation", { id: GenericId<"controlRows">; body: string }>(
  "controls:set",
);
const reusing = makeFunctionReference<"mutation", { id: GenericId<"controlRows">; body: string }>(
  "reused:set",
);
const loading = makeFunctionReference<"mutation", { id: GenericId<"controlRows">; body: string }>(
  "heavy:set",
);
const keeping = makeFunctionReference<"mutation", { id: GenericId<"controlRows"> }>("plain:keep");

export const written = internalMutationGeneric({
  args: { id: v.id("controlRows"), body: v.string() },
  handler: async (ctx, { id, body }) => {
    await ctx.db.patch(id, { body });
  },
});

export const keep = internalMutationGeneric({
  args: { id: v.id("controlRows") },
  handler: async (ctx, { id }) => {
    const row = await ctx.db.get(id);
    if (row !== null) await ctx.db.insert("plainSaves", { row: id, value: row });
  },
});

/** The `ceiling` check's plain Convex control for `ceilings:saves`, each write `callee`'s. */
export const nests = mutationGeneric({
  args: {
    run: v.string(),
    calls: v.number(),
    checkpoints: v.boolean(),
    callee: v.union(
      v.literal("plain"),
      v.literal("controls"),
      v.literal("reused"),
      v.literal("heavy"),
    ),
    dry: v.boolean(),
  },
  handler: async (ctx, { run, calls, checkpoints, callee, dry }) => {
    const rows = await ctx.db
      .query("controlRows")
      .withIndex("by_run", (q) => q.eq("run", run))
      .take(calls);
    const write = { plain: writing, controls: setting, reused: reusing, heavy: loading }[callee];
    for (const row of rows) await ctx.runMutation(write, { id: row._id, body: `${row.body}!` });
    if (checkpoints) for (const row of rows) await ctx.runMutation(keeping, { id: row._id });
    const { used } = (await ctx.meta.getTransactionMetrics()).databaseQueries;
    const spent = { queries: used, predicted: 0 };
    if (dry) throw new ConvexError(`fits ${rows.length} ${JSON.stringify(spent)}`);
    return spent;
  },
});

/**
 * A membership row of `user` in `vault` written around the replicated builders, as a dashboard
 * edit is: the forgery the `sealed` check delivers, which wraps nobody
 * (docs/spec/sync/keys.yaml, Refused).
 */
export const forge = mutationGeneric({
  args: { vault: v.id("vaults"), user: v.string() },
  handler: async (ctx, { vault, user }) => {
    await ctx.db.insert("vaultMembers", { vault, user });
  },
});

/** A vault of `run` with no member, which no device holds: the `sealed` check's withheld row. */
export const vault = mutationGeneric({
  args: { run: v.string() },
  handler: async (ctx, { run }) => await ctx.db.insert("vaults", { run, kind: "sealed" }),
});
