import { makeFunctionReference } from "convex/server";
import { type GenericId, v } from "convex/values";

import { replicated, revisions } from "./_embedded/joined";
import type { Snapshot } from "../../../../../docs/spec/fields/log.yaml";
import type { Serial } from "../../../../../docs/spec/mutations/nested.yaml";

/** The `joined` check (`bench/joined.ts`), over the `nested` check's rows. */

const history = revisions("nests");

const written = makeFunctionReference<"mutation", { id: GenericId<"nests">; body: string }>(
  "nests:write",
);

/** {@link Snapshot}: a named row read by `get` before the run writes its text. */
export const got = replicated.mutation({
  args: { id: v.id("nests") },
  handler: async (ctx, { id }) => {
    const row = await ctx.db.get(id);
    if (row !== null) await ctx.db.patch(id, { body: `${row.body}!` });
    return null;
  },
});

/** `got`'s write with no read before it. */
export const unread = replicated.mutation({
  args: { id: v.id("nests"), body: v.string() },
  handler: async (ctx, { id, body }) => {
    await ctx.db.patch(id, { body });
    return null;
  },
});

/** {@link Serial}: a revision checkpoint taken while a nested call writing its row is pending. */
export const revised = replicated.mutation({
  args: { id: v.id("nests") },
  handler: async (ctx, { id }) => {
    const pending = ctx.runMutation(written, { id, body: "revised" });
    await history.create(ctx, id);
    await pending;
    return null;
  },
});

/** A revision of the row with `spent` written to `value`: its `revId`. */
export const saved = replicated.mutation({
  args: { id: v.id("nests"), value: v.any() },
  handler: async (ctx, { id, value }) => {
    await ctx.db.patch(id, { spent: value });
    return (await history.create(ctx, id)).revId;
  },
});

/** `spent` written to `value`, then the revision `revId` restored over it, which retains it. */
export const swapped = replicated.mutation({
  args: { id: v.id("nests"), value: v.any(), revId: v.string() },
  handler: async (ctx, { id, value, revId }) => {
    await ctx.db.patch(id, { spent: value });
    await history.restore(ctx, id, revId);
    return null;
  },
});

/** The row's revisions as the deployment holds them: each one's value as its JSON's length. */
export const held = replicated.query({
  args: { id: v.id("nests") },
  handler: async (ctx, { id }) => {
    const { page } = await history.list(ctx, id, { numItems: 10, cursor: null });
    return page.map(({ origin, status, value }) => ({
      origin,
      status,
      bytes: JSON.stringify(value).length,
    }));
  },
});
