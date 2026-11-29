import { v } from "convex/values";

import { epochValidator } from "./sequenced/answers";
import { carriedValidator } from "./carried";
import { Uploads, bindRequestValidator, reserveRequestValidator } from "./uploads";
import { mutation, query } from "./server";
import { Stamp } from "./stamp";

export const experimental_reuseContext = true;

/** Reserve a replica's upload of one file: the file already bound to it, or `null` to upload. */
export const reserve = mutation({
  get args() {
    return { request: reserveRequestValidator(), epoch: epochValidator() };
  },
  get returns() {
    return v.union(v.string(), v.null());
  },
  handler: async (ctx, args) => {
    const row = await Stamp.row(ctx.db);
    Stamp.pushed(row, args.epoch);
    await Stamp.admit(ctx, row);
    return await new Uploads(ctx).reserve(args.request);
  },
});

/** Bind the file an upload URL stored to its reservation, answering the file bound. */
export const bind = mutation({
  get args() {
    return { request: bindRequestValidator(), epoch: epochValidator() };
  },
  get returns() {
    return v.string();
  },
  handler: async (ctx, args) => {
    const row = await Stamp.row(ctx.db);
    Stamp.pushed(row, args.epoch);
    await Stamp.admit(ctx, row);
    return await new Uploads(ctx).bind(args.request);
  },
});

/** Forget the upload a file deleted through a replicated mutation was bound to. */
export const forget = mutation({
  get args() {
    return { storageId: v.string() };
  },
  get returns() {
    return v.null();
  },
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
  get args() {
    return {
      identity: v.optional(v.string()),
      replicaId: v.string(),
      storageIds: v.array(v.string()),
    };
  },
  get returns() {
    return v.array(v.union(carriedValidator(), v.null()));
  },
  handler: async (ctx, { storageIds, ...owner }) => {
    await new Stamp(ctx.db).ensure();
    return await Uploads.carried(ctx.db, owner, storageIds);
  },
});
