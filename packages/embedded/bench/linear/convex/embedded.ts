import { internalMutationGeneric, makeFunctionReference } from "convex/server";
import { ConvexError, v } from "convex/values";

import { defineEmbedded } from "@estifanos-sh/convex-embedded/server";

import { components } from "../../../../../demos/notes/convex/_generated/api";
import { embeddedManifest } from "./embedded.generated";
import schema from "./schema";

const embedded = defineEmbedded({
  component: components.embedded,
  manifest: embeddedManifest,
  schema,
});
export const { page, push, pull, retire, hits } = embedded;
export const stored = embedded.version;

/**
 * The marks whose versions fail, one by an untyped throw and one by a `ConvexError`, and the
 * filter value that cures a title of them (the `handles` check).
 */
const POISON = "\u2620";
const TYPED = "\u2623";
const CURED = "~cured";

/**
 * The versions function the component calls by handle: `embedded.version`, refusing every version
 * of a title whose text holds `POISON` or `TYPED` while its `run` does not end with `CURED`, as an
 * application's own data failure, so the `handles` check holds one searched row whose placements
 * fail while other rows place, and every version of a late note holding `POISON` (`basezero`).
 */
export const version = internalMutationGeneric({
  args: {
    table: v.string(),
    id: v.string(),
    field: v.string(),
    text: v.string(),
    drop: v.optional(v.string()),
    replace: v.optional(v.string()),
  },
  handler: async (ctx, args): Promise<string | null> => {
    if (args.table === "lates" && args.text.includes(POISON))
      throw new Error(`late ${args.id} is poisoned: its versions fail`);
    const id = ctx.db.normalizeId("titles", args.id);
    const row = args.table === "titles" && id !== null ? await ctx.db.get(id) : null;
    if (typeof row?.run === "string" && !row.run.endsWith(CURED)) {
      if (args.text.includes(POISON))
        throw new Error(`title ${args.id} is poisoned: its versions fail`);
      if (args.text.includes(TYPED))
        throw new ConvexError({ code: "POISONED", message: `title ${args.id} is poisoned` });
    }
    return await ctx.runMutation(
      makeFunctionReference<"mutation", typeof args, string | null>("embedded:stored"),
      args,
    );
  },
});

// Convex keeps this module's evaluated context for the next call it serves, so a warm call
// evaluates no module (the embedded server and its engine); the module keeps no state.
export const experimental_reuseContext = true;
