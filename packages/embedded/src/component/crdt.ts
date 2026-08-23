import { paginationOptsValidator } from "convex/server";
import type {
  ActionBuilder,
  DataModelFromSchemaDefinition,
  GenericMutationCtx,
  GenericQueryCtx,
  MutationBuilder,
  QueryBuilder,
} from "convex/server";
import { actionGeneric, makeFunctionReference, mutationGeneric, queryGeneric } from "convex/server";
import { v } from "convex/values";
import { paginator } from "convex-helpers/server/pagination";

import { crdtValue, crdtValueValidator } from "./crdt/field";
import { deleteResult, deleteResultValidator } from "./model";
import schema from "./schema";

type DataModel = DataModelFromSchemaDefinition<typeof schema>;
type QueryCtx = GenericQueryCtx<DataModel>;
type MutationCtx = GenericMutationCtx<DataModel>;
type Field = DataModel["crdtFields"]["document"];
type Checkpoint = DataModel["crdtCheckpoints"]["document"];
const query = queryGeneric as QueryBuilder<DataModel, "public">;
const mutation = mutationGeneric as MutationBuilder<DataModel, "public">;
const action = actionGeneric as ActionBuilder<DataModel, "public">;
const MAX_REMOVE = 1_024;
const checkpointRequest = makeFunctionReference<
  "mutation",
  { table: string; rowId: string; field: string },
  { checkpointId: string } | null
>("crdt/checkpoint:request");
const compactionRun = makeFunctionReference<"action", { checkpointId: string }, null>(
  "crdt/compaction:run",
);

const crdtWhereValidator = v.union(
  v.object({ table: v.string(), rowId: v.string() }),
  v.object({ table: v.string() }),
  v.object({ detached: v.boolean() }),
);

export const get = query({
  args: { table: v.string(), rowId: v.string(), field: v.string() },
  returns: v.union(crdtValueValidator, v.null()),
  handler: async (ctx, args) => {
    const field = await ctx.db
      .query("crdtFields")
      .withIndex("by_table_and_rowid_and_field", (q) =>
        q.eq("table", args.table).eq("rowId", args.rowId).eq("field", args.field),
      )
      .unique();
    return field ? await crdtValue(ctx, field) : null;
  },
});

export const list = query({
  args: { where: v.optional(crdtWhereValidator), paginationOpts: paginationOptsValidator },
  returns: v.object({
    page: v.array(crdtValueValidator),
    isDone: v.boolean(),
    continueCursor: v.string(),
  }),
  handler: async (ctx, args) => {
    if (args.where === undefined) {
      return await pageResult(
        ctx,
        await paginator(ctx.db, schema).query("crdtFields").paginate(args.paginationOpts),
      );
    }
    if ("detached" in args.where) {
      const where = args.where as { detached: boolean };
      return await pageResult(
        ctx,
        await paginator(ctx.db, schema)
          .query("crdtFields")
          .withIndex("by_detached_and_updatedat", (q) => q.eq("detached", where.detached))
          .paginate(args.paginationOpts),
      );
    }
    if ("rowId" in args.where) {
      const where = args.where as { table: string; rowId: string };
      return await pageResult(
        ctx,
        await paginator(ctx.db, schema)
          .query("crdtFields")
          .withIndex("by_table_and_rowid_and_field", (q) =>
            q.eq("table", where.table).eq("rowId", where.rowId),
          )
          .paginate(args.paginationOpts),
      );
    }
    const where = args.where as { table: string };
    return await pageResult(
      ctx,
      await paginator(ctx.db, schema)
        .query("crdtFields")
        .withIndex("by_table_and_key", (q) => q.eq("table", where.table))
        .paginate(args.paginationOpts),
    );
  },
});

export const compact = action({
  args: { table: v.string(), rowId: v.string(), field: v.string() },
  returns: v.null(),
  handler: async (ctx, args) => {
    const request = await ctx.runMutation(checkpointRequest, args);
    if (request) await ctx.runAction(compactionRun, request);
    return null;
  },
});

export const remove = mutation({
  args: {
    table: v.string(),
    rowId: v.string(),
    field: v.string(),
    expectedEpoch: v.number(),
    numItems: v.number(),
  },
  returns: deleteResultValidator,
  handler: async (ctx, args) => {
    const field = await ctx.db
      .query("crdtFields")
      .withIndex("by_table_and_rowid_and_field", (q) =>
        q.eq("table", args.table).eq("rowId", args.rowId).eq("field", args.field),
      )
      .unique();
    if (!field) return deleteResult(0, true);
    // An epoch below the field's is superseded state that no live read or merge can reach, so it is
    // removable while the field stays active. The current epoch still requires a detached field.
    const historical = args.expectedEpoch < field.epoch;
    if (!historical && (!field.detached || field.epoch !== args.expectedEpoch)) {
      throw new Error("Only the expected detached CRDT epoch can be removed.");
    }
    const epoch = args.expectedEpoch;

    const limit = removeLimit(args.numItems);
    const payloads = await ctx.db
      .query("crdtPayloads")
      .withIndex("by_fieldid_and_epoch_and_appendcursor", (q) =>
        q.eq("fieldId", field._id).eq("epoch", epoch),
      )
      .take(limit + 1);
    const payloadPage = payloads.slice(0, limit);
    for (const payload of payloadPage) await ctx.db.delete("crdtPayloads", payload._id);
    if (payloads.length > limit) return deleteResult(payloadPage.length, false);

    let deleted = payloadPage.length;
    while (deleted < limit) {
      const [checkpoint] = await ctx.db
        .query("crdtCheckpoints")
        .withIndex("by_fieldid_and_epoch_and_throughcursor", (q) =>
          q.eq("fieldId", field._id).eq("epoch", epoch),
        )
        .take(1);
      if (!checkpoint) {
        if (historical) return deleteResult(deleted, true);
        await ctx.db.delete("crdtFields", field._id);
        return deleteResult(deleted + 1, true);
      }
      const result = await removeCheckpoint(ctx, checkpoint, limit - deleted);
      deleted += result.deleted;
      if (!result.isDone) return deleteResult(deleted, false);
    }
    return deleteResult(deleted, false);
  },
});

async function removeCheckpoint(
  ctx: MutationCtx,
  checkpoint: Checkpoint,
  limit: number,
): Promise<{ deleted: number; isDone: boolean }> {
  const [reference] = await ctx.db
    .query("revisionCrdt")
    .withIndex("by_checkpointid", (q) => q.eq("checkpointId", checkpoint._id))
    .take(1);
  if (reference) {
    throw new Error("Cannot remove a CRDT checkpoint referenced by a retained revision.");
  }
  const blobId = checkpoint.blobId;
  if (!blobId) {
    await ctx.db.delete("crdtCheckpoints", checkpoint._id);
    return deleteResult(1, true);
  }

  // revisionStaging owns a blob for an in-flight capture exactly like a retained revision does.
  const [checkpoints, staged, revisions] = await Promise.all([
    ctx.db
      .query("crdtCheckpoints")
      .withIndex("by_blobid", (q) => q.eq("blobId", blobId))
      .take(2),
    ctx.db
      .query("revisionStaging")
      .withIndex("by_blobid", (q) => q.eq("blobId", blobId))
      .take(1),
    ctx.db
      .query("revisionCrdt")
      .withIndex("by_blobid", (q) => q.eq("blobId", blobId))
      .take(1),
  ]);
  if (checkpoints.length > 1 || staged.length > 0 || revisions.length > 0) {
    await ctx.db.delete("crdtCheckpoints", checkpoint._id);
    return deleteResult(1, true);
  }

  // The blob row goes before its first chunk: a paged removal must never commit a readable blob
  // whose bytes it has already released, and a hash lookup can no longer adopt this one.
  const blob = await ctx.db.get(blobId);
  let deleted = 0;
  if (blob) {
    await ctx.db.delete("blobs", blob._id);
    deleted = 1;
  }
  const chunks = await ctx.db
    .query("blobChunks")
    .withIndex("by_blobid_and_ordinal", (q) => q.eq("blobId", blobId))
    .take(limit - deleted + 1);
  const chunkPage = chunks.slice(0, limit - deleted);
  for (const chunk of chunkPage) await ctx.db.delete("blobChunks", chunk._id);
  deleted += chunkPage.length;
  if (chunks.length > chunkPage.length) return deleteResult(deleted, false);
  if (deleted >= limit) return deleteResult(deleted, false);
  await ctx.db.delete("crdtCheckpoints", checkpoint._id);
  return deleteResult(deleted + 1, true);
}

async function pageResult(
  ctx: QueryCtx,
  rows: { page: Field[]; isDone: boolean; continueCursor: string },
) {
  return {
    page: await Promise.all(rows.page.map((field) => crdtValue(ctx, field))),
    isDone: rows.isDone,
    continueCursor: rows.continueCursor,
  };
}

function removeLimit(value: number): number {
  if (!Number.isSafeInteger(value) || value < 1) {
    throw new Error("numItems must be a positive integer.");
  }
  return Math.min(value, MAX_REMOVE);
}
