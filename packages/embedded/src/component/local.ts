import { revisionFunctions as functions } from "./definitions";
import type { MutationCtx } from "./server";

// The embedded component's `rev` module as plain definitions: a device runs it in its own engine
// without `convex/server`, as the pack's module `_component/embedded/rev`, and the store holds
// its tables under their prefix. The deployment registers the same functions with Convex's
// builders (`rev.ts`).

const base = { placement: "replicated", visibility: "internal" } as const;

export const create = {
  kind: "mutation",
  ...base,
  ...functions.create,
  handler: (ctx: MutationCtx, args: Parameters<typeof functions.create.handler>[1]) =>
    functions.create.handler(ctx, args, "replica"),
};

export const retain = {
  kind: "mutation",
  ...base,
  ...functions.retain,
  handler: (ctx: MutationCtx, args: Parameters<typeof functions.retain.handler>[1]) =>
    functions.retain.handler(ctx, args, "replica"),
};

export const restore = {
  kind: "mutation",
  ...base,
  ...functions.restore,
  handler: (ctx: MutationCtx, args: Parameters<typeof functions.restore.handler>[1]) =>
    functions.restore.handler(ctx, args, "replica"),
};

export const remove = {
  kind: "mutation",
  ...base,
  ...functions.remove,
  handler: (ctx: MutationCtx, args: Parameters<typeof functions.remove.handler>[1]) =>
    functions.remove.handler(ctx, args, "replica"),
};

export const get = { kind: "query", ...base, ...functions.get };

export const list = { kind: "query", ...base, ...functions.list };
