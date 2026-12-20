import { v } from "convex/values";

import {
  Keyrings,
  appendValidator,
  entriesValidator,
  headValidator,
  joinValidator,
  joinedValidator,
  recipientValidator,
  recipientsValidator,
} from "./keyring";
import { Reaper } from "./reaper";
import { internalMutation, mutation, query } from "./server";
import type { Rooted } from "../../../../docs/spec/fields/sealed.yaml";
import type { Appended, Invited, Retained } from "../../../../docs/spec/sync/keys.yaml";

export const experimental_reuseContext = true;

/** {@link Appended} */
export const append = mutation({
  get args() {
    return appendValidator().fields;
  },
  get returns() {
    return headValidator();
  },
  handler: async (ctx, call) => new Keyrings(ctx).append(ctx, call),
});

/** {@link Appended} */
export const entries = query({
  get args() {
    return {
      principal: v.string(),
      root: v.string(),
      from: v.number(),
      count: v.number(),
      via: v.optional(v.string()),
      token: v.optional(v.string()),
    };
  },
  get returns() {
    return entriesValidator();
  },
  handler: async (ctx, { principal, root, from, count, via, token }) =>
    new Keyrings(ctx).entries(principal, root, from, count, via, token),
});

/** {@link Retained} */
export const wrap = query({
  get args() {
    return { principal: v.string(), root: v.string(), member: v.string() };
  },
  get returns() {
    return v.union(
      v.object({
        key: v.string(),
        recipient: recipientValidator().fields.recipient,
        bytes: v.bytes(),
      }),
      v.null(),
    );
  },
  handler: async (ctx, { principal, root, member }) =>
    new Keyrings(ctx).wrap(principal, root, member),
});

/** {@link Retained} */
export const recipients = query({
  get args() {
    return {
      principal: v.string(),
      root: v.string(),
      key: v.string(),
      after: v.string(),
      count: v.number(),
      token: v.optional(v.string()),
    };
  },
  get returns() {
    return recipientsValidator();
  },
  handler: async (ctx, { principal, root, key, after, count, token }) =>
    new Keyrings(ctx).recipients(principal, root, key, after, count, token),
});

/** {@link Retained} */
export const reap = internalMutation({
  get args() {
    return { keyring: v.id("keyrings") };
  },
  get returns() {
    return v.null();
  },
  handler: async (ctx, { keyring }) => {
    await new Reaper(ctx).step(keyring);
    return null;
  },
});

/** {@link Appended} */
export const senders = query({
  get args() {
    return {
      principal: v.string(),
      root: v.string(),
      key: v.string(),
      after: v.string(),
      count: v.number(),
    };
  },
  get returns() {
    return v.array(v.object({ sender: v.string(), bytes: v.bytes() }));
  },
  handler: async (ctx, { principal, root, key, after, count }) =>
    new Keyrings(ctx).senders(principal, root, key, after, count),
});

/** {@link Appended} */
export const find = query({
  get args() {
    return {
      principal: v.string(),
      name: v.optional(v.object({ table: v.string(), row: v.string() })),
      user: v.optional(v.string()),
    };
  },
  get returns() {
    return v.array(v.string());
  },
  handler: async (ctx, { principal, name, user }) => new Keyrings(ctx).find(principal, name, user),
});

/** {@link Rooted} */
export const rooted = query({
  get args() {
    return { table: v.string(), row: v.string() };
  },
  get returns() {
    return v.union(v.literal("keyed"), v.literal("keyless"), v.literal("unrooted"));
  },
  handler: async (ctx, { table, row }) => await new Keyrings(ctx).rooted(table, row),
});

/** {@link Invited} */
export const join = mutation({
  get args() {
    return { principal: v.string(), ...joinValidator().fields };
  },
  get returns() {
    return joinedValidator();
  },
  handler: async (ctx, { principal, ...join }) => new Keyrings(ctx).join(ctx, principal, join),
});

/** {@link Invited} */
export const escrow = query({
  get args() {
    return { principal: v.string(), token: v.string() };
  },
  get returns() {
    return v.union(joinedValidator(), v.null());
  },
  handler: async (ctx, { principal, token }) => new Keyrings(ctx).escrow(principal, token),
});
