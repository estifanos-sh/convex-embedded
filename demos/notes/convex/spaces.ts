import { paginationOptsValidator, paginationResultValidator } from "convex/server";
import { ConvexError, v } from "convex/values";

import { replicated } from "./_embedded/spaces";
import { caller, member } from "./lib/access";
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
 * A new space, the caller its owner, with its home page, whose title is the space's name. A
 * private space also makes the caller the first of its `readers`, rooting its keyring; its name is
 * sealed by the next call (`pages.sealTitle`), since a call seals only to an audience that stands
 * when it is made.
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
    if (kind === "private") await ctx.db.insert("readers", { space, user });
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
