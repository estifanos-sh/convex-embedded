import { paginationOptsValidator, paginationResultValidator } from "convex/server";
import { ConvexError, v } from "convex/values";

import { replicated } from "./_embedded/invites";
import { caller, member, membership } from "./lib/access";
import { inviteRow } from "./lib/rows";
import { inviteRoleValidator } from "./schema";

const TOKEN = /^[0-9a-f]{32}$/;

/**
 * The row of an invite link to `space`, which only an owner may make: `token` is what
 * `keys.invite` answered once the keyring ordered the link's `Invite`, and whoever opens the link
 * first joins as `role` (`spaces.join`).
 */
export const create = replicated.mutation({
  args: { space: v.id("spaces"), token: v.string(), role: inviteRoleValidator },
  returns: v.id("invites"),
  handler: async (ctx, { space, token, role }) => {
    const { name } = await caller(ctx);
    await member(ctx, space, "owner");
    if (!TOKEN.test(token)) throw new ConvexError({ code: "INVALID_TOKEN" });
    const taken = await ctx.db
      .query("invites")
      .withIndex("by_token", (q) => q.eq("token", token))
      .unique();
    if (taken !== null) throw new ConvexError({ code: "INVALID_TOKEN" });
    return await ctx.db.insert("invites", { space, token, role, name });
  },
});

/** A space's links nobody has joined by yet, a page at a time, for its owners. */
export const list = replicated.query({
  args: { space: v.id("spaces"), paginationOpts: paginationOptsValidator },
  returns: paginationResultValidator(inviteRow),
  handler: async (ctx, { space, paginationOpts }) => {
    await member(ctx, space, "owner");
    return await ctx.db
      .query("invites")
      .withIndex("by_space_and_joined", (q) => q.eq("space", space).eq("joined", undefined))
      .paginate(paginationOpts);
  },
});

/** Turns a link off, which an owner may: nobody joins by it after. */
export const remove = replicated.mutation({
  args: { id: v.id("invites") },
  returns: v.null(),
  handler: async (ctx, { id }) => {
    const invite = await ctx.db.get(id);
    if (invite === null) throw new ConvexError({ code: "NOT_FOUND", id });
    await member(ctx, invite.space, "owner");
    await ctx.db.delete(id);
    return null;
  },
});

/**
 * The invite `token` names, for whoever opened its link (`keys.unlock` of its text answers the
 * token): the row itself, which `spaces.join` reads on the joiner's device, the space's name (a
 * private space's is sealed, so `null`), its home page, and whether the caller is a member
 * already. A link another person joined by, one turned off, or one whose row the inviter's device
 * has not yet written answers `null`.
 */
export const get = replicated.query({
  args: { token: v.string() },
  returns: v.union(
    v.object({
      invite: inviteRow,
      title: v.union(v.string(), v.null()),
      home: v.union(v.id("pages"), v.null()),
      member: v.boolean(),
    }),
    v.null(),
  ),
  handler: async (ctx, { token }) => {
    const { user } = await caller(ctx);
    const invite = await ctx.db
      .query("invites")
      .withIndex("by_token", (q) => q.eq("token", token))
      .unique();
    if (invite === null || (invite.joined !== undefined && invite.joined !== user)) return null;
    const space = await ctx.db.get(invite.space);
    if (space === null) return null;
    const home = space.home === undefined ? null : await ctx.db.get(space.home);
    return {
      invite,
      title: space.kind === "private" || home === null ? null : home.title,
      home: space.home ?? null,
      member: (await membership(ctx, invite.space)) !== null,
    };
  },
});

/** Who is in the space an open invite `token` names, a page at a time, for whoever opened its link. */
export const members = replicated.query({
  args: { token: v.string(), paginationOpts: paginationOptsValidator },
  returns: paginationResultValidator(v.object({ user: v.string(), name: v.string() })),
  handler: async (ctx, { token, paginationOpts }) => {
    const { user } = await caller(ctx);
    const invite = await ctx.db
      .query("invites")
      .withIndex("by_token", (q) => q.eq("token", token))
      .unique();
    if (invite === null || (invite.joined !== undefined && invite.joined !== user))
      throw new ConvexError({ code: "NOT_FOUND", id: token });
    const found = await ctx.db
      .query("members")
      .withIndex("by_space_and_user", (q) => q.eq("space", invite.space))
      .paginate(paginationOpts);
    return { ...found, page: found.page.map((one) => ({ user: one.user, name: one.name })) };
  },
});
