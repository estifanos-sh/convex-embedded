import { v } from "convex/values";

import {
  Keyrings,
  appendValidator,
  entriesValidator,
  headValidator,
  recipientValidator,
  recipientsValidator,
} from "./keyring";
import { Reaper } from "./reaper";
import { internalMutation, mutation, query } from "./server";
import type { Appended, Retained } from "../../../../docs/spec/sync/keys.yaml";

/** {@link Appended} */
export const append = mutation({
  args: appendValidator.fields,
  returns: headValidator,
  handler: async (ctx, call) => new Keyrings(ctx).append(ctx, call),
});

/** {@link Appended} */
export const entries = query({
  args: {
    principal: v.string(),
    root: v.string(),
    from: v.number(),
    count: v.number(),
    via: v.optional(v.string()),
  },
  returns: entriesValidator,
  handler: async (ctx, { principal, root, from, count, via }) =>
    new Keyrings(ctx).entries(principal, root, from, count, via),
});

/** {@link Retained} */
export const wrap = query({
  args: { principal: v.string(), root: v.string(), member: v.string() },
  returns: v.union(
    v.object({ key: v.string(), recipient: recipientValidator.fields.recipient, bytes: v.bytes() }),
    v.null(),
  ),
  handler: async (ctx, { principal, root, member }) =>
    new Keyrings(ctx).wrap(principal, root, member),
});

/** {@link Retained} */
export const recipients = query({
  args: {
    principal: v.string(),
    root: v.string(),
    key: v.string(),
    after: v.string(),
    count: v.number(),
  },
  returns: recipientsValidator,
  handler: async (ctx, { principal, root, key, after, count }) =>
    new Keyrings(ctx).recipients(principal, root, key, after, count),
});

/** {@link Retained}: one step of a keyring's reap pass. */
export const reap = internalMutation({
  args: { keyring: v.id("keyrings") },
  returns: v.null(),
  handler: async (ctx, { keyring }) => {
    await new Reaper(ctx).step(keyring);
    return null;
  },
});

/** {@link Appended} */
export const senders = query({
  args: {
    principal: v.string(),
    root: v.string(),
    key: v.string(),
    after: v.string(),
    count: v.number(),
  },
  returns: v.array(v.object({ sender: v.string(), bytes: v.bytes() })),
  handler: async (ctx, { principal, root, key, after, count }) =>
    new Keyrings(ctx).senders(principal, root, key, after, count),
});

/** {@link Appended} */
export const find = query({
  args: {
    principal: v.string(),
    name: v.optional(v.object({ table: v.string(), row: v.string() })),
    user: v.optional(v.string()),
  },
  returns: v.array(v.string()),
  handler: async (ctx, { principal, name, user }) => new Keyrings(ctx).find(principal, name, user),
});
