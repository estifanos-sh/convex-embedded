import { v } from "convex/values";

import { remote } from "./embedded";

/** Sentinel that exists only on the isolated remote-test deployment. */
export const read = remote.query({
  args: {},
  returns: v.object({
    fixture: v.literal("@estifanos-sh/convex-embedded/remote-test-fixture"),
  }),
  handler: () => ({
    fixture: "@estifanos-sh/convex-embedded/remote-test-fixture" as const,
  }),
});
