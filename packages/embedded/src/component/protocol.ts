import { v } from "convex/values";

import { stateRefused } from "../contract/wire";
import { Contract } from "./contract";
import { epochValidator } from "./sequenced/answers";
import { sealValidator } from "./seal";
import { Uploads, bindRequestValidator, reserveRequestValidator } from "./uploads";
import { mutation, query } from "./server";
import { Stamp } from "./stamp";
import type { Reserve, Bind, Provenance } from "../../../../docs/spec/files/upload.yaml";
import type { Named } from "../../../../docs/spec/fields/sealed.yaml";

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

/** {@link Named}; docs/spec/sync/reset.md, Refused */
export const seals = query({
  get args() {
    return {
      caller: v.optional(v.string()),
      storageIds: v.array(v.string()),
      page: v.optional(v.literal(true)),
    };
  },
  get returns() {
    return v.array(sealValidator());
  },
  handler: async (ctx, { caller, storageIds, page }) => {
    if (page === true && (await (await Contract.open(ctx.db)).stance()) !== "current")
      throw stateRefused();
    return await Uploads.seals(ctx, caller, storageIds);
  },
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
