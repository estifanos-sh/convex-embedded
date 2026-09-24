import type { ModuleMap } from "../runtime/registry";

/**
 * The component modules a replica runs in-process; the protocol stays on the deployment. A
 * replica's fields live in its native store, so its restore leaves them to the runtime.
 */
export const embeddedComponentModules: ModuleMap = {
  rev: async () => {
    const [rev, { Revisions }, { mutation }, { revisionValidator }] = await Promise.all([
      import("./rev"),
      import("./revision"),
      import("./server"),
      import("../contract/revision"),
    ]);
    return {
      ...rev,
      restore: mutation({
        args: rev.at,
        returns: revisionValidator,
        handler: (ctx, args) =>
          new Revisions(ctx, "replica").restore(args.table, args.rowId, args.revId),
      }),
    };
  },
};
