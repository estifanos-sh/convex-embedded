import { v } from "convex/values";

import {
  Joins,
  checkpointValidator,
  countersValidator,
  joinDrainValidator,
  joinFlushValidator,
  joinReplayValidator,
  joinHeadValidator,
} from "./joins";
import { Pass } from "./pass";
import { ReplicaId } from "./replicas";
import { basesValidator, epochValidator, readValidator } from "./sequenced/answers";
import { Fields } from "./sequenced/fields";
import { Replicas } from "./sequenced/replicas";
import {
  Uploads,
  bindRequestValidator,
  carriedValidator,
  reserveRequestValidator,
} from "./uploads";
import { mutation, query } from "./server";
import { Stamp } from "./stamp";
import type { Forward } from "../../../../docs/spec/sync/push.yaml";

/** Reserve a replica's upload of one file: the file already bound to it, or `null` to upload. */
export const reserve = mutation({
  args: { request: reserveRequestValidator, epoch: epochValidator },
  returns: v.union(v.string(), v.null()),
  handler: async (ctx, args) => {
    await Stamp.pushed(ctx.db, args.epoch);
    await Stamp.admit(ctx);
    return await new Uploads(ctx).reserve(args.request);
  },
});

/** Bind the file an upload URL stored to its reservation, answering the file bound. */
export const bind = mutation({
  args: { request: bindRequestValidator, epoch: epochValidator },
  returns: v.string(),
  handler: async (ctx, args) => {
    await Stamp.pushed(ctx.db, args.epoch);
    await Stamp.admit(ctx);
    return await new Uploads(ctx).bind(args.request);
  },
});

/** Forget the upload a file deleted through a replicated mutation was bound to. */
export const forget = mutation({
  args: { storageId: v.string() },
  returns: v.null(),
  handler: async (ctx, args) => {
    await Stamp.admit(ctx);
    await new Uploads(ctx).forget(args.storageId);
    return null;
  },
});

/**
 * The files a replay carries as its device's run stored them, each as the upload its replica
 * bound it to reserved it, or `null` when no upload of the replica holds it.
 */
export const carried = query({
  args: {
    identity: v.optional(v.string()),
    replicaId: v.string(),
    storageIds: v.array(v.string()),
  },
  returns: v.array(v.union(carriedValidator, v.null())),
  handler: async (ctx, { storageIds, ...owner }) => {
    await new Stamp(ctx.db).ensure();
    return await Uploads.carried(ctx.db, owner, storageIds);
  },
});

/**
 * Opens a replicated mutation run's join, answering the id its nested calls carry
 * (`server/run.ts`, `joins.ts`): a row only the run's own transaction holds, with, for a device's
 * record, what its nested calls read of the replay.
 */
export const join = mutation({
  args: {
    counters: countersValidator,
    replay: v.optional(
      v.object({
        ...joinReplayValidator.fields,
        bases: basesValidator,
        checkpoints: v.array(checkpointValidator),
      }),
    ),
  },
  returns: v.string(),
  handler: async (ctx, { counters, replay }) => {
    await Stamp.admit(ctx);
    return await new Joins(ctx.db).open(counters, replay);
  },
});

/**
 * The join `id` as a nested call joining it starts from: how far its run has gone, and the
 * record's counter and clock for a device's; `null` when the calling transaction does not hold it,
 * which no other transaction ever does.
 */
export const joined = query({
  args: { id: v.string() },
  returns: v.union(
    v.null(),
    v.object({
      counters: countersValidator,
      replay: v.optional(
        v.object({
          counter: v.number(),
          mutationTime: v.number(),
          randomSeed: v.string(),
          files: v.array(v.union(carriedValidator, v.null())),
        }),
      ),
    }),
  ),
  handler: async (ctx, { id }) => {
    const held = await Joins.held(ctx.db, id);
    if (held === null) return null;
    const { counters, replay } = held;
    return {
      counters,
      ...(replay === undefined
        ? {}
        : {
            replay: {
              counter: replay.counter,
              mutationTime: replay.mutationTime,
              randomSeed: replay.randomSeed,
              files: replay.files,
            },
          }),
    };
  },
});

/** Takes up what a joined run wrote since it last wrote to its join. */
export const flush = mutation({
  args: { id: v.id("joins"), flush: joinFlushValidator },
  returns: v.null(),
  handler: async (ctx, { id, flush }) => {
    await new Joins(ctx.db).flush(id, flush);
    return null;
  },
});

/** Where a joined run's join holds the values written to `rows`' collaborative fields. */
export const heads = query({
  args: { id: v.id("joins"), rows: v.array(v.object({ table: v.string(), rowId: v.string() })) },
  returns: v.array(joinHeadValidator),
  handler: (ctx, { id, rows }) => Joins.heads(ctx.db, id, rows),
});

/** The values a joined run's join holds under `ids`, in their order, as many as its result holds. */
export const values = query({
  args: { id: v.id("joins"), ids: v.array(v.id("joinValues")) },
  returns: v.array(v.any()),
  handler: (ctx, { id, ids }) => Joins.values(ctx.db, id, ids),
});

/** The `B` a joined run's join holds of `rows`' named fields, as many rows as its result holds. */
export const bases = query({
  args: {
    id: v.id("joins"),
    rows: v.array(v.object({ table: v.string(), rowId: v.string(), fields: v.array(v.string()) })),
  },
  returns: readValidator,
  handler: (ctx, { id, rows }) => Joins.bases(ctx.db, id, rows),
});

/** The replay's revision checkpoint `ordinal`, or `null` past its last. */
export const checkpoint = query({
  args: { id: v.id("joins"), ordinal: v.number() },
  returns: v.union(v.null(), checkpointValidator),
  handler: (ctx, { id, ordinal }) => Joins.checkpoint(ctx.db, id, ordinal),
});

/** A join's ledger, which its run takes back as its handler returns. */
export const drain = query({
  args: { id: v.id("joins") },
  returns: joinDrainValidator,
  handler: (ctx, { id }) => Joins.drain(ctx.db, id),
});

/** Ends a run's join before its transaction commits; a pass deletes what it held after. */
export const leave = mutation({
  args: { id: v.id("joins") },
  returns: v.null(),
  handler: async (ctx, { id }) => {
    await new Joins(ctx.db).leave(id);
    await new Pass(ctx).start({ pass: "sweep", join: id });
    return null;
  },
});

/** {@link Forward} */
export const shown = query({
  args: {
    identity: v.optional(v.string()),
    replicaId: v.string(),
    replicaRoot: v.string(),
    fields: v.array(v.string()),
  },
  returns: v.array(v.object({ field: v.string(), seq: v.number() })),
  handler: async (ctx, { identity, replicaId, replicaRoot, fields }) => {
    if (ReplicaId.decode(replicaId) === undefined) return [];
    const row = await Replicas.named(ctx.db, replicaId);
    if (row === null || !(await Replicas.binds(ctx.db, row, replicaRoot, identity))) return [];
    const heads = new Fields(ctx.db);
    const placed = [];
    for (const field of fields) {
      const head = await heads.row(field);
      if (head !== null) placed.push({ field, seq: head.seq });
    }
    return placed;
  },
});

// Convex keeps this module's evaluated context for the next call it serves (convex-backend
// `AnalyzedModule::reuse_context`), so a call evaluates no module; the component keeps no module
// state, so nothing leaks between calls.
export const experimental_reuseContext = true;
