import { mutationGeneric, queryGeneric } from "convex/server";
import { v } from "convex/values";

import { components } from "../../../../../demos/notes/convex/_generated/api";
import { Remint } from "../../../src/server/remint";
import type { Begin, Minted } from "../../../../../docs/spec/sync/reset.md";

/** Each row's lineage id, which names its fields: a device's insert keeps the id it minted. */
export const lineages = queryGeneric({
  args: { rows: v.array(v.object({ table: v.string(), id: v.string() })) },
  handler: (ctx, args) => ctx.runQuery(components.embedded.fields.lineages, args),
});

/** The component tables that still hold `field`: its control document is the last its pass deletes. */
export const kept = queryGeneric({
  args: { field: v.string() },
  handler: async (ctx, { field }) => {
    const [control, digest] = await Promise.all([
      ctx.runQuery(components.embedded.fields.control, { field }),
      ctx.runQuery(components.embedded.fields.digest, { field }),
    ]);
    return [...(control === null ? [] : ["control"]), ...(digest === null ? [] : ["rendered"])];
  },
});

export const control = queryGeneric({
  args: { field: v.string() },
  handler: (ctx, args) => ctx.runQuery(components.embedded.fields.control, args),
});

/** Writes nothing: a call the `reset` check waits to see in the function log, after every slice's. */
export const mark = mutationGeneric({
  args: {},
  handler: () => null,
});

/** Where the component's state stands against the deployment's wire contract. */
export const standing = queryGeneric({
  args: {},
  handler: (ctx) => ctx.runQuery(components.embedded.contracts.read, {}),
});

/** A device's `reset` ({@link Begin}): it hands the step minting the rows again, so the reset
 * ends on its own jobs, never stalled at its last slice for a call that hands it ({@link Minted}). */
export const reset = mutationGeneric({
  args: {},
  handler: async (ctx) => {
    const found = await ctx.runQuery(components.embedded.contracts.read, {});
    await ctx.runMutation(components.embedded.contracts.reset, { remint: await Remint.handle() });
    return found;
  },
});
