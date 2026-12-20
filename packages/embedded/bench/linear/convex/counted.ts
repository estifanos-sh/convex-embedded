import { log } from "convex/server";
import { v } from "convex/values";

import { replicated } from "./_embedded/counted";
import { components } from "./mount";

/**
 * One more of `name` on the sharded counter the deployment installs, the handler catching what the
 * call throws: whether it landed. On a device that throw is the refusal of a call only the
 * deployment decides, and the run is forwarded whatever the handler makes of it, so the answer is
 * the deployment's run's, `true` (docs/spec/mutations/replay.yaml, Deployment; the `forwarded`
 * row, `bench/core/src/scale/paired/forwarded.rs`).
 */
export const caught = replicated.mutation({
  args: { name: v.string() },
  returns: v.boolean(),
  handler: async (ctx, { name }) => {
    try {
      await ctx.runMutation(components.shardedCounter.public.add, { name, count: 1, shards: 1 });
      return true;
    } catch {
      return false;
    }
  },
});

/**
 * An audit log line, the handler catching what `log.audit` throws: whether it was written. The
 * audit log is the deployment's, so as {@link caught} the answer is the deployment's run's, `true`.
 */
export const audited = replicated.mutation({
  args: { action: v.string() },
  returns: v.boolean(),
  handler: async (_ctx, { action }) => {
    try {
      await log.audit({ action });
      return true;
    } catch {
      return false;
    }
  },
});
