import { paginationOptsValidator, paginationResultValidator } from "convex/server";
import { ConvexError, type GenericId, v } from "convex/values";

import { replicated, type MutationCtx } from "./_embedded/members";
import { caller, member } from "./lib/access";
import { memberRow } from "./lib/rows";
import { roleValidator } from "./schema";

/** A space's members, a page at a time, for any member to read. */
export const list = replicated.query({
  args: { space: v.id("spaces"), paginationOpts: paginationOptsValidator },
  returns: paginationResultValidator(memberRow),
  handler: async (ctx, { space, paginationOpts }) => {
    await member(ctx, space, "viewer");
    return await ctx.db
      .query("members")
      .withIndex("by_space_and_user", (q) => q.eq("space", space))
      .paginate(paginationOpts);
  },
});

/**
 * Adds the user `user`, their principal, shown as `name`, into `space` as `role`, which only an
 * owner may. The add is also the keyring's `Add` of the user: the inviter's device adds them only
 * under a pin that fits the space, its own act or a member's add, and lists them in
 * `keys.state.unverified` until one does (docs/spec/sync/keys.yaml, Trusted); an invite link
 * (`invites.ts`) is that pin.
 */
export const create = replicated.mutation({
  args: { space: v.id("spaces"), user: v.string(), name: v.string(), role: roleValidator },
  returns: v.id("members"),
  handler: async (ctx, { space, user, name, role }) => {
    await member(ctx, space, "owner");
    const shown = name.trim();
    if (shown === "") throw new ConvexError({ code: "INVALID_NAME" });
    const existing = await ctx.db
      .query("members")
      .withIndex("by_space_and_user", (q) => q.eq("space", space).eq("user", user))
      .unique();
    if (existing !== null) throw new ConvexError({ code: "ALREADY_MEMBER", id: existing._id });
    await ctx.db.insert("readers", { space, user });
    return await ctx.db.insert("members", { space, user, name: shown, role });
  },
});

/** Sets a member's role, which only an owner may; a space always keeps an owner. */
export const update = replicated.mutation({
  args: { id: v.id("members"), role: roleValidator },
  returns: v.null(),
  handler: async (ctx, { id, role }) => {
    const target = await ctx.db.get(id);
    if (target === null) throw new ConvexError({ code: "NOT_FOUND", id });
    await member(ctx, target.space, "owner");
    if (target.role === "owner" && role !== "owner") await ensureOwnerLeft(ctx, target.space, id);
    await ctx.db.patch(id, { role });
    return null;
  },
});

/**
 * Removes a member, which an owner may do to anyone and a member to themselves; also the keyring's
 * `Remove`, after which the space's next seal is under a fresh generation and its room crosses
 * them no frame written after (docs/spec/sync/peers.yaml, Room).
 */
export const remove = replicated.mutation({
  args: { id: v.id("members") },
  returns: v.null(),
  handler: async (ctx, { id }) => {
    const target = await ctx.db.get(id);
    if (target === null) throw new ConvexError({ code: "NOT_FOUND", id });
    const { user } = await caller(ctx);
    if (target.user !== user) await member(ctx, target.space, "owner");
    if (target.role === "owner") await ensureOwnerLeft(ctx, target.space, id);
    const keyring = await ctx.db
      .query("readers")
      .withIndex("by_space_and_user", (q) => q.eq("space", target.space).eq("user", target.user))
      .unique();
    if (keyring !== null) await ctx.db.delete(keyring._id);
    await ctx.db.delete(id);
    return null;
  },
});

/** Throws unless `space` has an owner besides `leaving`. */
async function ensureOwnerLeft(
  ctx: MutationCtx,
  space: GenericId<"spaces">,
  leaving: GenericId<"members">,
): Promise<void> {
  for await (const row of ctx.db
    .query("members")
    .withIndex("by_space_and_user", (q) => q.eq("space", space)))
    if (row.role === "owner" && row._id !== leaving) return;
  throw new ConvexError({ code: "LAST_OWNER", id: space });
}
