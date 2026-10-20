import { actionGeneric } from "convex/server";
import { ConvexError, v } from "convex/values";

// The `actions` product check (`bench/actions.ts`): the deployment's own actions, which a device
// runs on its replication session and never itself.

/** Answers its arguments, with the note id the deployment checked. */
export const echo = actionGeneric({
  args: { text: v.string(), note: v.optional(v.id("notes")) },
  handler: async (_ctx, args) => args,
});

/** Throws an application error carrying `code`. */
export const refuse = actionGeneric({
  args: { code: v.string() },
  handler: async (_ctx, { code }) => {
    throw new ConvexError({ code });
  },
});

/** Answers after `ms`, long past the moment the check cuts the device's socket under it. */
export const linger = actionGeneric({
  args: { ms: v.number() },
  handler: async (_ctx, { ms }) => {
    await new Promise((resolve) => setTimeout(resolve, ms));
    return ms;
  },
});
