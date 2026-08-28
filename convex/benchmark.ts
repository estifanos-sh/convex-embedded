import { paginationOptsValidator, paginationResultValidator } from "convex/server";
import { v } from "convex/values";

import { remote } from "./embedded";

const metric = v.object({ remaining: v.number(), used: v.number() });
const metrics = v.object({
  bytesRead: metric,
  bytesWritten: metric,
  databaseQueries: metric,
  documentsRead: metric,
  documentsWritten: metric,
  functionsScheduled: metric,
  scheduledFunctionArgsBytes: metric,
});

const block = v.object({
  blockId: v.string(),
  order: v.number(),
  projection: v.string(),
  revision: v.number(),
});

const blockResult = v.object({
  blockId: v.string(),
  id: v.id("benchmarkBlocks"),
  order: v.number(),
  projection: v.string(),
  revision: v.number(),
});
const blockPage = paginationResultValidator(blockResult);

const updateResult = v.object({
  bytes: v.bytes(),
  updateId: v.string(),
});

const update = v.object({
  bytes: v.bytes(),
  updateId: v.string(),
});

function bounded(value: number, maximum: number): number {
  if (!Number.isInteger(value) || value < 1 || value > maximum) {
    throw new Error(`limit must be an integer between 1 and ${maximum}`);
  }
  return value;
}

export const status = remote.query({
  args: {},
  returns: v.object({
    class: v.union(v.literal("s16"), v.literal("s256"), v.literal("d1024"), v.literal("d2048")),
    name: v.string(),
    region: v.union(v.string(), v.null()),
  }),
  handler: async (ctx) => await ctx.meta.getDeploymentMetadata(),
});

export const documentCreate = remote.mutation({
  args: {
    documentId: v.string(),
    projection: v.string(),
    revision: v.number(),
    runId: v.string(),
  },
  returns: v.object({ id: v.id("benchmarkDocuments"), metrics }),
  handler: async (ctx, args) => {
    const id = await ctx.db.insert("benchmarkDocuments", args);
    return { id, metrics: await ctx.meta.getTransactionMetrics() };
  },
});

export const documentRead = remote.query({
  args: { documentId: v.string(), runId: v.string() },
  returns: v.object({
    metrics,
    projection: v.string(),
    revision: v.number(),
  }),
  handler: async (ctx, { documentId, runId }) => {
    const document = await ctx.db
      .query("benchmarkDocuments")
      .withIndex("by_runId_and_documentId", (range) =>
        range.eq("runId", runId).eq("documentId", documentId),
      )
      .unique();
    if (document === null) throw new Error("benchmark document not found");
    return {
      metrics: await ctx.meta.getTransactionMetrics(),
      projection: document.projection,
      revision: document.revision,
    };
  },
});

export const documentUpdate = remote.mutation({
  args: {
    id: v.id("benchmarkDocuments"),
    projection: v.string(),
    revision: v.number(),
  },
  returns: v.object({ metrics }),
  handler: async (ctx, { id, projection, revision }) => {
    await ctx.db.patch("benchmarkDocuments", id, { projection, revision });
    return { metrics: await ctx.meta.getTransactionMetrics() };
  },
});

export const blocksCreate = remote.mutation({
  args: {
    blocks: v.array(block),
    documentId: v.string(),
    runId: v.string(),
  },
  returns: v.object({ ids: v.array(v.id("benchmarkBlocks")), metrics }),
  handler: async (ctx, { blocks, documentId, runId }) => {
    if (blocks.length === 0 || blocks.length > 512) {
      throw new Error("blocks must contain between 1 and 512 entries");
    }
    const ids = [];
    for (const entry of blocks) {
      ids.push(await ctx.db.insert("benchmarkBlocks", { ...entry, documentId, runId }));
    }
    return { ids, metrics: await ctx.meta.getTransactionMetrics() };
  },
});

export const blocksRead = remote.query({
  args: { documentId: v.string(), limit: v.number(), runId: v.string() },
  returns: v.object({ blocks: v.array(blockResult), metrics }),
  handler: async (ctx, { documentId, limit, runId }) => {
    const rows = await ctx.db
      .query("benchmarkBlocks")
      .withIndex("by_runId_and_documentId_and_order", (range) =>
        range.eq("runId", runId).eq("documentId", documentId),
      )
      .take(bounded(limit, 1024));
    return {
      blocks: rows.map(({ _id, blockId, order, projection, revision }) => ({
        blockId,
        id: _id,
        order,
        projection,
        revision,
      })),
      metrics: await ctx.meta.getTransactionMetrics(),
    };
  },
});

export const blocksPage = remote.query({
  args: {
    documentId: v.string(),
    paginationOpts: paginationOptsValidator,
    runId: v.string(),
  },
  returns: v.object({ metrics, result: blockPage }),
  handler: async (ctx, { documentId, paginationOpts, runId }) => {
    const result = await ctx.db
      .query("benchmarkBlocks")
      .withIndex("by_runId_and_documentId_and_order", (range) =>
        range.eq("runId", runId).eq("documentId", documentId),
      )
      .paginate(paginationOpts);
    return {
      metrics: await ctx.meta.getTransactionMetrics(),
      result: {
        ...result,
        page: result.page.map(({ _id, blockId, order, projection, revision }) => ({
          blockId,
          id: _id,
          order,
          projection,
          revision,
        })),
      },
    };
  },
});

export const blockUpdate = remote.mutation({
  args: {
    id: v.id("benchmarkBlocks"),
    projection: v.string(),
    revision: v.number(),
  },
  returns: v.object({ metrics }),
  handler: async (ctx, { id, projection, revision }) => {
    await ctx.db.patch("benchmarkBlocks", id, { projection, revision });
    return { metrics: await ctx.meta.getTransactionMetrics() };
  },
});

export const updateCreate = remote.mutation({
  args: {
    blockId: v.string(),
    bytes: v.bytes(),
    documentId: v.string(),
    runId: v.string(),
    updateId: v.string(),
  },
  returns: v.object({ id: v.id("benchmarkUpdates"), metrics }),
  handler: async (ctx, args) => {
    const id = await ctx.db.insert("benchmarkUpdates", {
      ...args,
      commitTs: ctx.db.vars.commitTs,
    });
    return { id, metrics: await ctx.meta.getTransactionMetrics() };
  },
});

export const updatesCreate = remote.mutation({
  args: {
    blockId: v.string(),
    documentId: v.string(),
    runId: v.string(),
    updates: v.array(update),
  },
  returns: v.object({ metrics, written: v.number() }),
  handler: async (ctx, { blockId, documentId, runId, updates }) => {
    if (updates.length === 0 || updates.length > 512) {
      throw new Error("updates must contain between 1 and 512 entries");
    }
    for (const entry of updates) {
      await ctx.db.insert("benchmarkUpdates", {
        ...entry,
        blockId,
        commitTs: ctx.db.vars.commitTs,
        documentId,
        runId,
      });
    }
    return { metrics: await ctx.meta.getTransactionMetrics(), written: updates.length };
  },
});

export const updatesRead = remote.query({
  args: { blockId: v.string(), limit: v.number(), runId: v.string() },
  returns: v.object({ metrics, updates: v.array(updateResult) }),
  handler: async (ctx, { blockId, limit, runId }) => {
    const rows = await ctx.db
      .query("benchmarkUpdates")
      .withIndex("by_runId_and_blockId_and_commitTs_and_updateId", (range) =>
        range.eq("runId", runId).eq("blockId", blockId),
      )
      .take(bounded(limit, 1024));
    return {
      metrics: await ctx.meta.getTransactionMetrics(),
      updates: rows.map(({ bytes, updateId }) => ({ bytes, updateId })),
    };
  },
});

export const remove = remote.mutation({
  args: { limit: v.number(), runId: v.string() },
  returns: v.object({ done: v.boolean(), metrics, removed: v.number() }),
  handler: async (ctx, { limit, runId }) => {
    const take = bounded(limit, 512);
    const updates = await ctx.db
      .query("benchmarkUpdates")
      .withIndex("by_runId_and_blockId", (range) => range.eq("runId", runId))
      .take(take);
    if (updates.length > 0) {
      for (const row of updates) await ctx.db.delete("benchmarkUpdates", row._id);
      return {
        done: false,
        metrics: await ctx.meta.getTransactionMetrics(),
        removed: updates.length,
      };
    }
    const blocks = await ctx.db
      .query("benchmarkBlocks")
      .withIndex("by_runId_and_blockId", (range) => range.eq("runId", runId))
      .take(take);
    if (blocks.length > 0) {
      for (const row of blocks) await ctx.db.delete("benchmarkBlocks", row._id);
      return {
        done: false,
        metrics: await ctx.meta.getTransactionMetrics(),
        removed: blocks.length,
      };
    }
    const documents = await ctx.db
      .query("benchmarkDocuments")
      .withIndex("by_runId_and_documentId", (range) => range.eq("runId", runId))
      .take(take);
    for (const row of documents) await ctx.db.delete("benchmarkDocuments", row._id);
    return {
      done: documents.length === 0,
      metrics: await ctx.meta.getTransactionMetrics(),
      removed: documents.length,
    };
  },
});
