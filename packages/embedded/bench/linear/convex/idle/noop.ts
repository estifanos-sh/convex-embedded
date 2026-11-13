import { mutationGeneric, queryGeneric } from "convex/server";
import { v } from "convex/values";

export const write = mutationGeneric({ args: {}, returns: v.null(), handler: async () => null });

export const read = queryGeneric({ args: {}, returns: v.null(), handler: async () => null });
