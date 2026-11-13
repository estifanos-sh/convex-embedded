import { internalMutationGeneric } from "convex/server";
import { v } from "convex/values";
import "@estifanos-sh/convex-embedded/internal/replicated";

import "./notes";

export const write = internalMutationGeneric({
  args: {},
  returns: v.null(),
  handler: async () => null,
});
