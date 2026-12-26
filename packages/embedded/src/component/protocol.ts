import { v } from "convex/values";

import { epochValidator } from "./sequenced/answers";
import { carriedValidator } from "./carried";
import { sealValidator } from "./seal";
import { Uploads, bindRequestValidator, reserveRequestValidator } from "./uploads";
import { mutation, query } from "./server";
import { Stamp } from "./stamp";
import type { Reserve, Bind, Provenance } from "../../../../docs/spec/files/upload.yaml";
import type { Replayed } from "../../../../docs/spec/files/storage.yaml";
import type { Attached, Named } from "../../../../docs/spec/fields/sealed.yaml";

export const experimental_reuseContext = true;

/** {@link Reserve} */
export const reserve = mutation({
  get args() {
    return { request: reserveRequestValidator(), epoch: epochValidator() };
  },
  get returns() {
    return v.union(v.string(), v.null());
  },
  handler: async (ctx, args) => {
    await Stamp.admitted(ctx, args.epoch);
    return await new Uploads(ctx).reserve(args.request);
  },
});

/** {@link Bind} */
export const bind = mutation({
  get args() {
    return { request: bindRequestValidator(), epoch: epochValidator() };
  },
  get returns() {
    return v.string();
  },
  handler: async (ctx, args) => {
    await Stamp.admitted(ctx, args.epoch);
    return await new Uploads(ctx).bind(args.request);
  },
});

/** {@link Named} */
export const seals = query({
  get args() {
    return { caller: v.optional(v.string()), storageIds: v.array(v.string()) };
  },
  get returns() {
    return v.array(sealValidator());
  },
  handler: async (ctx, args) => await Uploads.seals(ctx, args.caller, args.storageIds),
});

/** {@link Attached} */
export const roomed = query({
  get args() {
    return {
      files: v.array(v.object({ storageId: v.string(), table: v.string(), row: v.string() })),
    };
  },
  get returns() {
    return v.array(v.boolean());
  },
  handler: async (ctx, args) => await Uploads.roomed(ctx.db, args.files),
});

/** {@link Provenance} */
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

/** {@link Replayed} */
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
