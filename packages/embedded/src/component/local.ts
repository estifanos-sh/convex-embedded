import type { ObjectType } from "convex/values";

import type { ModuleMap } from "../runtime/registry";
import type { MutationCtx } from "./server";

/**
 * The component modules a replica runs in-process; the protocol stays on the deployment. A
 * replica's fields live in its native store, so its restore leaves them to the runtime. They
 * register as the runtime's own plain definitions, so the browser never loads `convex/server`.
 */
export const embeddedComponentModules: ModuleMap = {
  rev: async () => {
    const [{ at, revisionFunctions: functions }, { Revisions }] = await Promise.all([
      import("./definitions"),
      import("./revision"),
    ]);
    const placement = "replicated";
    return {
      at,
      create: { kind: "mutation", placement, ...functions.create },
      retain: { kind: "mutation", placement, ...functions.retain },
      restoreRead: { kind: "query", placement, visibility: "internal", ...functions.restoreRead },
      get: { kind: "query", placement, ...functions.get },
      list: { kind: "query", placement, ...functions.list },
      restore: {
        kind: "mutation",
        placement,
        ...functions.restore,
        handler: (ctx: MutationCtx, args: ObjectType<typeof at>) =>
          new Revisions(ctx, "replica").restore(args.table, args.rowId, args.revId),
      },
      remove: { kind: "mutation", placement, ...functions.remove },
    };
  },
};
