import { v } from "convex/values";

import { query } from "./_generated/server";

/** Sentinel that exists only on the isolated remote-test deployment. */
export const read = query({
  args: {},
  returns: v.object({
    fixture: v.literal("@estifanos-sh/convex-embedded/remote-test-fixture"),
  }),
  handler: () => ({
    fixture: "@estifanos-sh/convex-embedded/remote-test-fixture" as const,
  }),
});
