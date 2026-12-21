import { ConvexError, type Infer, v } from "convex/values";

import {
  Keyrings,
  appendValidator,
  headValidator,
  joinValidator,
  joinedValidator,
  keyringAnswerValidator,
  keyringReadValidator,
} from "./keyring";
import type { Usage } from "../lib/limit";
import { Meter } from "./meter";
import { Reaper } from "./reaper";
import { Stamp } from "./stamp";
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
  handler: async (ctx, call) => {
    await Stamp.admit(ctx);
    return await new Keyrings(ctx).append(ctx, call);
  },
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
  handler: async (ctx, { principal, name, user }) =>
    (await Keyrings.open(ctx)).find(principal, name, user),
});

/** {@link Rooted} */
export const rooted = query({
  get args() {
    return { table: v.string(), row: v.string() };
  },
  get returns() {
    return v.union(v.literal("keyed"), v.literal("keyless"), v.literal("unrooted"));
  },
  handler: async (ctx, { table, row }) => await (await Keyrings.open(ctx)).rooted(table, row),
});

/** {@link Invited} */
export const join = mutation({
  get args() {
    return { principal: v.string(), ...joinValidator().fields };
  },
  get returns() {
    return joinedValidator();
  },
  handler: async (ctx, { principal, ...join }) => {
    await Stamp.admit(ctx);
    return await new Keyrings(ctx).join(ctx, principal, join);
  },
});

/** docs/spec/sync/remote.yaml, Keyrings */
export const reads = query({
  get args() {
    return {
      principal: v.string(),
      key: v.string(),
      reads: v.array(v.object({ key: v.string(), read: keyringReadValidator() })),
    };
  },
  get returns() {
    return v.array(keyringAnswerValidator());
  },
  handler: async (ctx, { principal, key, reads }) => {
    const keyrings = await Keyrings.open(ctx);
    const meter = new Meter(ctx);
    const answers: Infer<ReturnType<typeof keyringAnswerValidator>>[] = [];
    let most: Partial<Usage> = {};
    for (const { key: named, read } of reads) {
      const metrics = await meter.metrics();
      if (answers.length > 0 && Meter.short(metrics, Meter.times(most, 2)) !== undefined) break;
      try {
        answers.push({ key: named, value: await keyrings.read({ principal, key }, read) });
      } catch (error) {
        if (!(error instanceof ConvexError)) throw error;
        answers.push({ key: named, refused: { message: error.message, data: error.data } });
      }
      most = Meter.most(most, Meter.usage(metrics), await meter.used());
    }
    return answers;
  },
});
