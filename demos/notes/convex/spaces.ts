import { paginationOptsValidator, paginationResultValidator } from "convex/server";
import { ConvexError, v } from "convex/values";

import { replicated } from "./_embedded/spaces";
import { caller, member, membership } from "./lib/access";
import { memberRow, pageRow, spaceRow } from "./lib/rows";
import { read as readTime } from "./time";

/**
 * The caller's spaces, a page at a time, each its membership, its row and a shared space's home
 * page, whole so a device holds them and runs every handler that checks them offline. A private
 * space's home is left out: its sealed title would make a device that cannot open it yet refuse
 * the whole list (docs/spec/fields/sealed.yaml, Delivered), where `pages:get` of `space.home` waits
 * for that space's name alone.
 */
export const list = replicated.query({
  args: { paginationOpts: paginationOptsValidator },
  returns: paginationResultValidator(
    v.object({ member: memberRow, space: spaceRow, home: v.union(pageRow, v.null()) }),
  ),
  handler: async (ctx, { paginationOpts }) => {
    const { user } = await caller(ctx);
    const memberships = await ctx.db
      .query("members")
      .withIndex("by_user", (q) => q.eq("user", user))
      .paginate(paginationOpts);
    const page = [];
    for (const membership of memberships.page) {
      const space = await ctx.db.get(membership.space);
      if (space === null) continue;
      const home =
        space.kind === "private" || space.home === undefined ? null : await ctx.db.get(space.home);
      page.push({ member: membership, space, home });
    }
    return { ...memberships, page };
  },
});

/** One space the caller is a member of, with its page tree. */
export const get = replicated.query({
  args: { id: v.id("spaces") },
  returns: v.object({ member: memberRow, space: spaceRow }),
  handler: async (ctx, { id }) => {
    const membership = await member(ctx, id, "viewer");
    const space = await ctx.db.get(id);
    if (space === null) throw new ConvexError({ code: "NOT_FOUND", id });
    return { member: membership, space };
  },
});

/**
 * A new space, the caller its owner and the first of its `readers`, rooting its keyring, with its
 * home page, whose title is the space's name. A private space's name is sealed by the next call
 * (`pages.sealTitle`), since a call seals only to an audience that stands when it is made.
 */
export const create = replicated.mutation({
  args: {
    kind: v.union(v.literal("shared"), v.literal("private")),
    title: v.string(),
  },
  returns: v.object({ space: v.id("spaces"), home: v.id("pages") }),
  handler: async (ctx, { kind, title }) => {
    const { user, name } = await caller(ctx);
    if (kind === "private" && title !== "")
      throw new ConvexError({ code: "SEALED", field: "title" });
    const space = await ctx.db.insert("spaces", { kind, pages: [] });
    await ctx.db.insert("members", { space, user, name, role: "owner" });
    await ctx.db.insert("readers", { space, user });
    const home = await ctx.db.insert("pages", {
      space,
      title,
      updatedAt: readTime(),
    });
    await ctx.db.insert("meta", { space, page: home, tags: [] });
    await ctx.db.insert("orders", { space, page: home, blocks: [] });
    await ctx.db.patch(space, { home });
    return { space, home };
  },
});

/**
 * The application's join (docs/spec/sync/keys.yaml, Invited): the caller becomes a member of the
 * space the invite `token` names, in the invite's role, unless another person joined by it
 * already. Called with the token `keys.unlock` of the link's text answered once it filed the join,
 * so the `readers` row it inserts admits that join and the caller's device completes it; a caller
 * already a member is answered the space, writing nothing.
 */
export const join = replicated.mutation({
  args: { token: v.string() },
  returns: v.id("spaces"),
  handler: async (ctx, { token }) => {
    const { user, name } = await caller(ctx);
    const invite = await ctx.db
      .query("invites")
      .withIndex("by_token", (q) => q.eq("token", token))
      .unique();
    if (invite === null || (invite.joined !== undefined && invite.joined !== user))
      throw new ConvexError({ code: "NOT_FOUND", id: token });
    if ((await membership(ctx, invite.space)) !== null) return invite.space;
    await ctx.db.insert("members", { space: invite.space, user, name, role: invite.role });
    await ctx.db.insert("readers", { space: invite.space, user });
    await ctx.db.patch(invite._id, { joined: user });
    return invite.space;
  },
});
