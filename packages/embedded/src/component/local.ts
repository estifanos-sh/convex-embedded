import type { ModuleMap } from "../runtime/registry";
import type { MutationCtx } from "./server";

/**
 * The component modules a replica runs in-process; the protocol stays on the deployment. A
 * replica's fields live in its native store, so its restore leaves them to the runtime. They
 * register as the runtime's own plain definitions, so the browser never loads `convex/server`.
 */
export const embeddedComponentModules: ModuleMap = {
  rev: async () => {
    const { at, revisionFunctions: functions } = await import("./definitions");
    const placement = "replicated";
    const { create, retain, restore, remove } = functions;
    return {
      at,
      create: {
        kind: "mutation",
        placement,
        ...create,
        handler: (ctx: MutationCtx, args: Parameters<typeof create.handler>[1]) =>
          create.handler(ctx, args, "replica"),
      },
      retain: {
        kind: "mutation",
        placement,
        ...retain,
        handler: (ctx: MutationCtx, args: Parameters<typeof retain.handler>[1]) =>
          retain.handler(ctx, args, "replica"),
      },
      restoreRead: { kind: "query", placement, visibility: "internal", ...functions.restoreRead },
      get: { kind: "query", placement, ...functions.get },
      list: { kind: "query", placement, ...functions.list },
      restore: {
        kind: "mutation",
        placement,
        ...restore,
        handler: (ctx: MutationCtx, args: Parameters<typeof restore.handler>[1]) =>
          restore.handler(ctx, args, "replica"),
      },
      remove: {
        kind: "mutation",
        placement,
        ...remove,
        handler: (ctx: MutationCtx, args: Parameters<typeof remove.handler>[1]) =>
          remove.handler(ctx, args, "replica"),
      },
    };
  },
};
