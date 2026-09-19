import { paginationOptsValidator } from "convex/server";
import type {
  DataModelFromSchemaDefinition,
  GenericMutationCtx,
  GenericQueryCtx,
  MutationBuilder,
  QueryBuilder,
} from "convex/server";
import { mutationGeneric, queryGeneric } from "convex/server";
import { v } from "convex/values";
import { paginator } from "convex-helpers/server/pagination";

import { checkpointRemove, mergeValue, mergeValueValidator } from "./merge/field";
import { lineageEnsure } from "./merge/lineage";
import { deleteResult, deleteResultValidator } from "./model";
import schema from "./schema";

type DataModel = DataModelFromSchemaDefinition<typeof schema>;
type QueryCtx = GenericQueryCtx<DataModel>;
type MutationCtx = GenericMutationCtx<DataModel>;
type Field = DataModel["fields"]["document"];
type Checkpoint = DataModel["checkpoints"]["document"];
const query = queryGeneric as QueryBuilder<DataModel, "public">;
const mutation = mutationGeneric as MutationBuilder<DataModel, "public">;
const MAX_REMOVE = 1_024;

const mergeWhereValidator = v.union(
  v.object({ table: v.string(), rowId: v.string() }),
  v.object({ table: v.string() }),
  v.object({ detached: v.boolean() }),
);

export const get = query({
  args: { table: v.string(), rowId: v.string(), field: v.string() },
  returns: v.union(mergeValueValidator, v.null()),
  handler: async (ctx, args) => {
    const field = await ctx.db
      .query("fields")
      .withIndex("by_table_and_rowid_and_field", (q) =>
        q.eq("table", args.table).eq("rowId", args.rowId).eq("field", args.field),
      )
      .unique();
    return field ? await mergeValue(ctx, field) : null;
  },
});

export const list = query({
  args: { where: v.optional(mergeWhereValidator), paginationOpts: paginationOptsValidator },
  returns: v.object({
    page: v.array(mergeValueValidator),
    isDone: v.boolean(),
    continueCursor: v.string(),
  }),
  handler: async (ctx, args) => {
    if (args.where === undefined) {
      return await pageResult(
        ctx,
        await paginator(ctx.db, schema).query("fields").paginate(args.paginationOpts),
      );
    }
    if ("detached" in args.where) {
      const where = args.where as { detached: boolean };
      return await pageResult(
        ctx,
        await paginator(ctx.db, schema)
          .query("fields")
          .withIndex("by_detached_and_updatedat", (q) => q.eq("detached", where.detached))
          .paginate(args.paginationOpts),
      );
    }
    if ("rowId" in args.where) {
      const where = args.where as { table: string; rowId: string };
      return await pageResult(
        ctx,
        await paginator(ctx.db, schema)
          .query("fields")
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
        .query("fields")
        .withIndex("by_table_and_key", (q) => q.eq("table", where.table))
        .paginate(args.paginationOpts),
    );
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
      .query("fields")
      .withIndex("by_table_and_rowid_and_field", (q) =>
        q.eq("table", args.table).eq("rowId", args.rowId).eq("field", args.field),
      )
      .unique();
    if (!field) return deleteResult(0, true);
    const historical = args.expectedEpoch < field.epoch;
    if (!historical && (!field.detached || field.epoch !== args.expectedEpoch)) {
      throw new Error("Only the expected detached merge epoch can be removed.");
    }
    const epoch = args.expectedEpoch;

    const limit = removeLimit(args.numItems);
    const payloads = await ctx.db
      .query("effects")
      .withIndex("by_fieldid_and_epoch_and_appendcursor", (q) =>
        q.eq("fieldId", field._id).eq("epoch", epoch),
      )
      .take(limit + 1);
    const payloadPage = payloads.slice(0, limit);
    for (const payload of payloadPage) await ctx.db.delete("effects", payload._id);
    if (payloads.length > limit) return deleteResult(payloadPage.length, false);

    let deleted = payloadPage.length;
    while (deleted < limit) {
      const [checkpoint] = await ctx.db
        .query("checkpoints")
        .withIndex("by_fieldid_and_epoch_and_throughcursor", (q) =>
          q.eq("fieldId", field._id).eq("epoch", epoch),
        )
        .take(1);
      if (!checkpoint) {
        if (historical) return deleteResult(deleted, true);
        await lineageEnsure(ctx, field, field.epoch + 1);
        await ctx.db.delete("fields", field._id);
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
  const result = await checkpointRemove(ctx, checkpoint, limit);
  if (!result) {
    throw new Error("Cannot remove a merge checkpoint referenced by a retained revision.");
  }
  return result;
}

async function pageResult(
  ctx: QueryCtx,
  rows: { page: Field[]; isDone: boolean; continueCursor: string },
) {
  return {
    page: await Promise.all(rows.page.map((field) => mergeValue(ctx, field))),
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
