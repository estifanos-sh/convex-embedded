import { paginationOptsValidator, paginationResultValidator } from "convex/server";
import { ConvexError, type GenericId, v } from "convex/values";

import { internal } from "./_generated/api";
import { replicated, revisions, type QueryCtx } from "./_embedded/spaces";
import { caller, member, membership } from "./lib/access";
import { memberRow, nameRow, spaceRow } from "./lib/rows";
import { sealedName } from "./schema";

/**
 * The caller's spaces, a page at a time, each its membership, its row and a shared space's name
 * row, whole so a device holds them and runs every handler that checks them offline. A private
 * space's name is left out: its sealed name would make a device that cannot open it yet refuse the
 * whole list (docs/spec/fields/sealed.yaml, Delivered), where `name` waits for that space alone.
 */
export const list = replicated.query({
  args: { paginationOpts: paginationOptsValidator },
  returns: paginationResultValidator(
    v.object({ member: memberRow, space: spaceRow, name: v.union(nameRow, v.null()) }),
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
      const name = space.kind === "private" ? null : await nameOf(ctx, space._id);
      page.push({ member: membership, space, name });
    }
    return { ...memberships, page };
  },
});

/** A space's name row, `null` once the space is gone; a private space's sealed name opened. */
export const name = replicated.query({
  args: { id: v.id("spaces") },
  returns: v.union(nameRow, v.null()),
  handler: async (ctx, { id }) => {
    await member(ctx, id, "viewer");
    return await nameOf(ctx, id);
  },
});

async function nameOf(ctx: QueryCtx, space: GenericId<"spaces">) {
  return await ctx.db
    .query("names")
    .withIndex("by_space", (q) => q.eq("space", space))
    .unique();
}

/** One space the caller is a member of, with its page tree, as `list` answers it. */
export const get = replicated.query({
  args: { id: v.id("spaces") },
  returns: v.object({ member: memberRow, space: spaceRow, name: v.union(nameRow, v.null()) }),
  handler: async (ctx, { id }) => {
    const membership = await member(ctx, id, "viewer");
    const space = await ctx.db.get(id);
    if (space === null) throw new ConvexError({ code: "NOT_FOUND", id });
    const name = space.kind === "private" ? null : await nameOf(ctx, id);
    return { member: membership, space, name };
  },
});

/**
 * A new space named `name`, the caller its owner and the first of its `readers`, rooting its
 * keyring; it holds no page. A private space's name is `""` here and sealed by the next call
 * (`seal`), since a call seals only to an audience that stands when it is made.
 */
export const create = replicated.mutation({
  args: {
    kind: v.union(v.literal("shared"), v.literal("private")),
    name: v.string(),
  },
  returns: v.id("spaces"),
  handler: async (ctx, { kind, name }) => {
    const owner = await caller(ctx);
    if (kind === "private" && name !== "") throw new ConvexError({ code: "SEALED", field: "name" });
    const space = await ctx.db.insert("spaces", { kind, pages: [] });
    await ctx.db.insert("members", { space, ...owner, role: "owner" });
    await ctx.db.insert("readers", { space, user: owner.user });
    await ctx.db.insert("names", { space, name });
    return space;
  },
});

/** A private space's name, sealed: the head run decides between two concurrent ones. */
export const seal = replicated.mutation({
  args: { space: v.id("spaces"), sealed: sealedName },
  returns: v.null(),
  handler: async (ctx, { space, sealed }) => {
    await member(ctx, space, "editor");
    const row = await ctx.db
      .query("names")
      .withIndex("by_space", (q) => q.eq("space", space))
      .unique();
    if (row === null) throw new ConvexError({ code: "NOT_FOUND", id: space });
    await ctx.db.patch(row._id, { sealed });
    return null;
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

const history = revisions("pages");

/**
 * Deletes a space, which only an owner may, at once and for good. Its `readers` go in this call:
 * only a member's own device deletes a keyring's membership (docs/spec/sync/keys.yaml, Added), so
 * the owner's run removes every member from the space's keyring. Its `members`, its name and the
 * space row go with them, so every access check refuses what is left; `sweep` deletes the rest a
 * page a transaction, since a space's pages have no bound a transaction's limits hold.
 */
export const remove = replicated.mutation({
  args: { id: v.id("spaces") },
  returns: v.null(),
  handler: async (ctx, { id }) => {
    await member(ctx, id, "owner");
    for await (const row of ctx.db
      .query("readers")
      .withIndex("by_space_and_user", (q) => q.eq("space", id)))
      await ctx.db.delete(row._id);
    for await (const row of ctx.db
      .query("members")
      .withIndex("by_space_and_user", (q) => q.eq("space", id)))
      await ctx.db.delete(row._id);
    for await (const row of ctx.db.query("names").withIndex("by_space", (q) => q.eq("space", id)))
      await ctx.db.delete(row._id);
    await ctx.db.delete(id);
    await ctx.scheduler.runAfter(0, internal.spaces.sweep, { space: id });
    return null;
  },
});

/**
 * A removed space's next page, its tags and its savepoints' revisions, then itself for the rest;
 * `pages.sweep` deletes the page's blocks, orders, files, comments and saved rows. Once no page is
 * left, the space's invite rows.
 */
export const sweep = replicated.internalMutation({
  args: { space: v.id("spaces") },
  returns: v.null(),
  handler: async (ctx, { space }) => {
    const page = await ctx.db
      .query("pages")
      .withIndex("by_space_and_trashedAt_and_updatedAt", (q) => q.eq("space", space))
      .first();
    if (page === null) {
      for await (const row of ctx.db
        .query("invites")
        .withIndex("by_space_and_joined", (q) => q.eq("space", space)))
        await ctx.db.delete(row._id);
      return null;
    }
    for await (const row of ctx.db
      .query("meta")
      .withIndex("by_page", (q) => q.eq("page", page._id)))
      await ctx.db.delete(row._id);
    let cursor: string | null = null;
    for (let done = false; !done;) {
      const listed = await history.list(ctx, page._id, { numItems: 64, cursor });
      for (const revision of listed.page)
        if (revision.status !== "active") await history.remove(ctx, page._id, revision.revId);
      ({ continueCursor: cursor, isDone: done } = listed);
    }
    await ctx.db.delete(page._id);
    await ctx.scheduler.runAfter(0, internal.pages.sweep, { pages: [page._id] });
    await ctx.scheduler.runAfter(0, internal.spaces.sweep, { space });
    return null;
  },
});
