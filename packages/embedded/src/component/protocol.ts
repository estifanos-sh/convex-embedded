import { v } from "convex/values";

import {
  Joins,
  joinDrainValidator,
  joinFlushValidator,
  joinHeldValidator,
  joinHoldingValidator,
} from "./joins";
import { Pass } from "./pass";
import { epochValidator } from "./sequenced/answers";
import {
  Uploads,
  bindRequestValidator,
  carriedValidator,
  reserveRequestValidator,
} from "./uploads";
import { mutation, query } from "./server";
import { Stamp } from "./stamp";
import type { Join } from "../../../../docs/spec/mutations/nested.yaml";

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
    if (await Stamp.stands(ctx)) await new Uploads(ctx).forget(args.storageId);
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
 * Takes up what a joined run wrote since it last wrote to its join, answering the join: the one
 * `id` names, or one this flush makes, admitted to the state a device's record writes or standing
 * as a hosted run's write does ({@link Join}).
 */
export const flush = mutation({
  args: { id: v.optional(v.id("joins")), replayed: v.boolean(), flush: joinFlushValidator },
  returns: v.string(),
  handler: async (ctx, { id, replayed, flush }) => {
    const joins = new Joins(ctx.db);
    let join = id;
    if (join === undefined) {
      if (replayed) await Stamp.admit(ctx);
      else await Stamp.stands(ctx);
      join = await joins.open();
    }
    await joins.flush(join, flush);
    return join;
  },
});

/** Where a joined run's join holds `rows`' collaborative values, with those the run does not hold. */
export const heads = query({
  args: { id: v.id("joins"), rows: v.array(joinHoldingValidator) },
  returns: v.array(joinHeldValidator),
  handler: (ctx, { id, rows }) => Joins.heads(ctx.db, id, rows),
});

/** The values a joined run's join holds under `ids`, in their order, as many as its result holds. */
export const values = query({
  args: { id: v.id("joins"), ids: v.array(v.id("joinValues")) },
  returns: v.array(v.any()),
  handler: (ctx, { id, ids }) => Joins.values(ctx.db, id, ids),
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

// Convex keeps this module's evaluated context for the next call it serves (convex-backend
// `AnalyzedModule::reuse_context`), so a call evaluates no module; the component keeps no module
// state, so nothing leaks between calls.
export const experimental_reuseContext = true;
