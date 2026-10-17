import { v } from "convex/values";

import { Uploads, bindRequestValidator, reserveRequestValidator } from "./uploads";
import { mutation } from "./server";

/** Reserve a replica's upload of one file: the file already bound to it, or `null` to upload. */
export const reserve = mutation({
  args: { request: reserveRequestValidator },
  returns: v.union(v.string(), v.null()),
  handler: (ctx, args) => new Uploads(ctx).reserve(args.request),
});

/** Bind the file an upload URL stored to its reservation, answering the file bound. */
export const bind = mutation({
  args: { request: bindRequestValidator },
  returns: v.string(),
  handler: (ctx, args) => new Uploads(ctx).bind(args.request),
});

/** Forget the upload a file deleted through a replicated mutation was bound to. */
export const forget = mutation({
  args: { storageId: v.string() },
  returns: v.null(),
  handler: async (ctx, args) => {
    await new Uploads(ctx).forget(args.storageId);
    return null;
  },
});

// Convex keeps this module's evaluated context for the next call it serves (convex-backend
// `AnalyzedModule::reuse_context`), so a call evaluates no module; the component keeps no module
// state, so nothing leaks between calls.
export const experimental_reuseContext = true;
