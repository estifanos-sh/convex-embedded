import { paginationOptsValidator, paginationResultValidator } from "convex/server";
import { ConvexError, type GenericId, v } from "convex/values";

import { internal } from "./_generated/api";
import { replicated, type MutationCtx, type QueryCtx } from "./_embedded/spaces";
import { caller, member, membership, principal } from "./lib/access";
import { room } from "./lib/room";
import { memberRow, nameRow, spaceRow } from "./lib/rows";
import { sealedName } from "./schema";

export const experimental_reuseContext = true;

/** One of the caller's spaces as `list` and `get` answer it. */
const entry = v.object({ member: memberRow, space: spaceRow, name: v.union(nameRow, v.null()) });

/**
 * The caller's spaces, a page at a time, each its membership, its row and its name row, whole so a
 * device holds them and runs every handler that checks them offline. A private space's name this
 * device cannot open yet reads as its envelope, in place (docs/spec/fields/sealed.yaml, Delivered).
 */
export const list = replicated.query({
  args: { paginationOpts: paginationOptsValidator },
  returns: paginationResultValidator(entry),
  handler: async (ctx, { paginationOpts }) => {
    const user = await principal(ctx);
    const memberships = await ctx.db
      .query("members")
      .withIndex("by_user", (q) => q.eq("user", user))
      .paginate(paginationOpts);
    const page = [];
    for (const membership of memberships.page) {
      const space = await ctx.db.get(membership.space);
      if (space === null) continue;
      const name = await nameOf(ctx, space._id);
      page.push({ member: membership, space, name });
    }
    return { ...memberships, page };
  },
});

async function nameOf(ctx: QueryCtx, space: GenericId<"spaces">) {
  return await ctx.db
    .query("names")
    .withIndex("by_space", (q) => q.eq("space", space))
    .unique();
}

/** One space the caller is a member of, as `list` answers it. */
export const get = replicated.query({
  args: { id: v.id("spaces") },
  returns: v.object({ ...entry.fields, seated: v.boolean() }),
  handler: async (ctx, { id }) => {
    const membership = await member(ctx, id, "viewer");
    const space = await ctx.db.get(id);
    if (space === null) throw new ConvexError({ code: "NOT_FOUND", id });
    const name = await nameOf(ctx, id);
    const seated = (await readerOf(ctx, id, membership.user)) !== null;
    return { member: membership, space, name, seated };
  },
});

async function readerOf(ctx: QueryCtx, space: GenericId<"spaces">, user: string) {
  return await ctx.db
    .query("readers")
    .withIndex("by_space_and_user", (q) => q.eq("space", space).eq("user", user))
    .unique();
}

/**
 * Seats the caller, a member of `space` whom no `readers` row names, in the space's keyring: their
 * own device inserts the row, as the keyring's membership is only ever a member's own write, and
 * where no device seated the space yet, as for a space the deployment's own code made
 * (`samples.ts`), that insert roots its keyring (docs/spec/sync/keys.yaml, Founded, Borne). Every
 * app calls it as a space opens that `get` answers unseated, once the device's keys are unlocked,
 * since a locked device is refused (Loaded); a caller already seated writes nothing.
 */
export const seat = replicated.mutation({
  args: { space: v.id("spaces") },
  returns: v.null(),
  handler: async (ctx, { space }) => {
    const { user } = await member(ctx, space, "viewer");
    if ((await readerOf(ctx, space, user)) === null)
      await ctx.db.insert("readers", { space, user });
    return null;
  },
});

/**
 * A new space named `name`, the caller its owner and the first of its `readers`, rooting its
 * keyring; it holds no page. A private space's name is sealed at this call's commit to the space it
 * creates (docs/spec/fields/sealed.yaml, Call).
 */
export const create = replicated.mutation({
  args: {
    kind: v.union(v.literal("shared"), v.literal("private")),
    name: sealedName,
  },
  returns: v.id("spaces"),
  handler: async (ctx, { kind, name }) => {
    const owner = await caller(ctx);
    const space = await ctx.db.insert("spaces", { kind });
    await ctx.db.insert("members", { space, ...owner, role: "owner" });
    await ctx.db.insert("readers", { space, user: owner.user });
    await ctx.db.insert("names", { space, name });
    return space;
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

/**
 * Deletes a space, which only an owner may, at once and for good. Its `readers` go in this call:
 * only a member's own device deletes a keyring's membership (docs/spec/sync/keys.yaml, Refused), so
 * the owner's run removes every member from the space's keyring. Its `members`, its name and the
 * space row go with them, so every access check refuses what is left; `sweep` deletes the rest,
 * as many pages a transaction as its limits have room for, since a space's pages have no bound
 * one transaction holds.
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
 * A removed space's pages, each its tags and its row, as many as the transaction has {@link room}
 * for, then itself for the rest; `pages.sweep` deletes each page's content and revisions. Once no
 * page is left, the space's invite rows.
 */
export const sweep = replicated.internalMutation({
  args: { space: v.id("spaces") },
  returns: v.null(),
  handler: async (ctx, { space }) => {
    if (!(await room(ctx))) return await later(ctx, space);
    for await (const page of ctx.db
      .query("pages")
      .withIndex("by_space_and_trashedAt_and_updatedAt", (q) => q.eq("space", space))) {
      if (!(await room(ctx))) return await later(ctx, space);
      for await (const row of ctx.db
        .query("meta")
        .withIndex("by_page", (q) => q.eq("page", page._id)))
        await ctx.db.delete(row._id);
      await ctx.db.delete(page._id);
      await ctx.scheduler.runAfter(0, internal.pages.sweep, { space, page: page._id });
    }
    if (!(await room(ctx))) return await later(ctx, space);
    for await (const row of ctx.db
      .query("invites")
      .withIndex("by_space_and_joined", (q) => q.eq("space", space)))
      if (await room(ctx)) await ctx.db.delete(row._id);
      else return await later(ctx, space);
    return null;
  },
});

/** Schedules the rest of a {@link sweep} this transaction had no room for. */
async function later(ctx: MutationCtx, space: GenericId<"spaces">): Promise<null> {
  await ctx.scheduler.runAfter(0, internal.spaces.sweep, { space });
  return null;
}
