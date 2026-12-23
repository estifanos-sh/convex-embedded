import { paginationOptsValidator, paginationResultValidator } from "convex/server";
import { revisionRowValidator } from "@estifanos-sh/convex-embedded/values";
import { ConvexError, type GenericId, type Infer, v } from "convex/values";

import { replicated, revisions, type MutationCtx } from "./_embedded/members";
import { caller, member } from "./lib/access";
import { memberRow, readerRow } from "./lib/rows";
import { roleValidator } from "./schema";

/**
 * A space's members, a page at a time, for any member to read, each with its `readers` row, the
 * keyring membership `remove` deletes, so the device that shows a member holds the row its removal
 * reads (docs/spec/sync/keys.yaml, Added).
 */
export const list = replicated.query({
  args: { space: v.id("spaces"), paginationOpts: paginationOptsValidator },
  returns: paginationResultValidator(
    v.object({ ...memberRow.fields, reader: v.union(readerRow, v.null()) }),
  ),
  handler: async (ctx, { space, paginationOpts }) => {
    await member(ctx, space, "viewer");
    const listed = await ctx.db
      .query("members")
      .withIndex("by_space_and_user", (q) => q.eq("space", space))
      .paginate(paginationOpts);
    const page = [];
    for (const row of listed.page) {
      const reader = await ctx.db
        .query("readers")
        .withIndex("by_space_and_user", (q) => q.eq("space", space).eq("user", row.user))
        .unique();
      page.push({ ...row, reader });
    }
    return { ...listed, page };
  },
});

/**
 * The members among `users` of a space, each found by its index entry, so the cost is the users
 * asked for, at most a Convex array's 8,192 (docs.convex.dev/production/state/limits).
 */
export const named = replicated.query({
  args: { space: v.id("spaces"), users: v.array(v.string()) },
  returns: v.array(memberRow),
  handler: async (ctx, { space, users }) => {
    await member(ctx, space, "viewer");
    const rows = [];
    for (const user of users) {
      const row = await ctx.db
        .query("members")
        .withIndex("by_space_and_user", (q) => q.eq("space", space).eq("user", user))
        .unique();
      if (row !== null) rows.push(row);
    }
    return rows;
  },
});

const history = revisions("members");

/**
 * A write of this space's members the deployment refused, while it needs you: each member row's
 * newest revision, the newest of those while it is `rejected`, null otherwise. The device keeps a
 * refused write as that revision alone, never through its call (docs/spec/mutations/revisions.yaml,
 * Archive, Origin), so this is how the Members sheet learns a role change or removal was turned
 * away; `dismiss` removes it once seen.
 */
export const refused = replicated.query({
  args: { space: v.id("spaces") },
  returns: v.union(v.object({ member: v.id("members"), revision: revisionRowValidator }), v.null()),
  handler: async (ctx, { space }) => {
    await member(ctx, space, "viewer");
    const one = { cursor: null, numItems: 1 };
    let newest: {
      member: GenericId<"members">;
      revision: Infer<typeof revisionRowValidator>;
    } | null = null;
    for await (const row of ctx.db
      .query("members")
      .withIndex("by_space_and_user", (q) => q.eq("space", space))) {
      const held = (await history.list(ctx, row._id, one)).page[0];
      if (held !== undefined && (newest === null || held.createdAt > newest.revision.createdAt))
        newest = { member: row._id, revision: held };
    }
    return newest?.revision.origin === "rejected" ? newest : null;
  },
});

/** Removes the refused write `refused` answers, once its device has shown it (Kept). */
export const dismiss = replicated.mutation({
  args: { id: v.id("members"), revId: v.string() },
  returns: v.null(),
  handler: async (ctx, { id, revId }) => {
    const target = await ctx.db.get(id);
    if (target === null) throw new ConvexError({ code: "NOT_FOUND", id });
    await member(ctx, target.space, "viewer");
    return await history.remove(ctx, id, revId);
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
    .withIndex("by_space_and_role", (q) => q.eq("space", space).eq("role", "owner")))
    if (row._id !== leaving) return;
  throw new ConvexError({ code: "LAST_OWNER", id: space });
}
