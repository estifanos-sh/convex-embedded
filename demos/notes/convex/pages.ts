import {
  paginationOptsValidator,
  paginationResultValidator,
  type DocumentByName,
} from "convex/server";
import { ConvexError, type GenericId, v } from "convex/values";

import { internal } from "./_generated/api";
import { replicated, type DataModel, type MutationCtx, type QueryCtx } from "./_embedded/pages";
import { kind, member } from "./lib/access";
import { blockRow, metaRow, orderRow, pageRow } from "./lib/rows";
import { added, beneath, dropped, moved } from "./lib/tree";
import { sealedTitle } from "./schema";
import { read as readTime } from "./time";
import { rebase } from "../lib/title";

type Page = DocumentByName<DataModel, "pages">;
type PageId = GenericId<"pages">;

/** How long a trashed page stays restorable before the deployment deletes it, as Notion keeps one. */
const RETENTION_MS = 30 * 24 * 60 * 60 * 1000;

/** The longest tag a page takes. */
const TAG_LENGTH = 32;

/** The page, once the caller holds `role` in its space. */
async function reach(
  ctx: QueryCtx | MutationCtx,
  id: PageId,
  role: "viewer" | "editor",
): Promise<Page> {
  return (await reached(ctx, id, role)).page;
}

/** The page once the caller holds `role` in its space, and the caller's membership. */
async function reached(ctx: QueryCtx | MutationCtx, id: PageId, role: "viewer" | "editor") {
  // A mutation reaches the deployment's plain tables too, so its reader is not the query's type.
  const page = "scheduler" in ctx ? await ctx.db.get(id) : await ctx.db.get(id);
  if (page === null) throw new ConvexError({ code: "NOT_FOUND", id });
  return { page, writer: await member(ctx, page.space, role) };
}

// docs/engineering/lexicon.yaml, Entities
/**
 * A page and its tags and lock, whole so a device holds both and edits the page offline, or
 * `null` once it is gone.
 */
export const get = replicated.query({
  args: { id: v.id("pages") },
  returns: v.union(v.object({ page: pageRow, meta: v.union(metaRow, v.null()) }), v.null()),
  handler: async (ctx, { id }) => {
    const page = await ctx.db.get(id);
    if (page === null) return null;
    await member(ctx, page.space, "viewer");
    const meta = await ctx.db
      .query("meta")
      .withIndex("by_page", (q) => q.eq("page", id))
      .unique();
    return { page, meta };
  },
});

/**
 * When the page was last written and by whom: the later of its own row's write (title, seal,
 * icon) and its last-written block's, read through `by_page_and_editedAt`, so no block write
 * touches the page's row. `by` names another member as the space's `members` row does, and is
 * `null` for the caller's own write or a writer no longer a member; `null` whole, as `get`'s, once
 * the page is gone.
 */
export const edited = replicated.query({
  args: { id: v.id("pages") },
  returns: v.union(v.object({ at: v.number(), by: v.union(v.string(), v.null()) }), v.null()),
  handler: async (ctx, { id }) => {
    const page = await ctx.db.get(id);
    if (page === null) return null;
    const reader = await member(ctx, page.space, "viewer");
    const block = await ctx.db
      .query("blocks")
      .withIndex("by_page_and_editedAt", (q) => q.eq("page", id))
      .order("desc")
      .first();
    const last =
      block?.editedAt !== undefined && block.editedAt > page.updatedAt
        ? { at: block.editedAt, user: block.editedBy }
        : { at: page.updatedAt, user: page.editedBy };
    if (last.user === undefined || last.user === reader.user) return { at: last.at, by: null };
    const author = last.user;
    const other = await ctx.db
      .query("members")
      .withIndex("by_space_and_user", (q) => q.eq("space", page.space).eq("user", author))
      .unique();
    return { at: last.at, by: other?.name ?? null };
  },
});

/** A space's pages outside the trash, most recently edited first, a page at a time. */
export const list = replicated.query({
  args: { space: v.id("spaces"), paginationOpts: paginationOptsValidator },
  returns: paginationResultValidator(pageRow),
  handler: async (ctx, { space, paginationOpts }) => {
    await member(ctx, space, "viewer");
    return await ctx.db
      .query("pages")
      .withIndex("by_space_and_trashedAt_and_updatedAt", (q) =>
        q.eq("space", space).eq("trashedAt", undefined),
      )
      .order("desc")
      .paginate(paginationOpts);
  },
});

/** A space's trashed pages, most recently trashed first, a page at a time. */
export const trashed = replicated.query({
  args: { space: v.id("spaces"), paginationOpts: paginationOptsValidator },
  returns: paginationResultValidator(pageRow),
  handler: async (ctx, { space, paginationOpts }) => {
    await member(ctx, space, "viewer");
    return await ctx.db
      .query("pages")
      .withIndex("by_space_and_trashedAt_and_updatedAt", (q) =>
        q.eq("space", space).gt("trashedAt", 0),
      )
      .order("desc")
      .paginate(paginationOpts);
  },
});

/**
 * A space's pages whose title matches `query`, most relevant first, a page at a time. A private
 * space's titles are sealed, so its pages match nothing here: the device searches what it opened
 * (`lib/workspace.ts`).
 */
export const search = replicated.query({
  args: { space: v.id("spaces"), query: v.string(), paginationOpts: paginationOptsValidator },
  returns: paginationResultValidator(pageRow),
  handler: async (ctx, { space, query, paginationOpts }) => {
    await member(ctx, space, "viewer");
    return await ctx.db
      .query("pages")
      .withSearchIndex("search_title", (q) => q.search("title", query).eq("space", space))
      .paginate(paginationOpts);
  },
});

/**
 * A new page in `space` under `parent` (a top-level page when null) after its sibling `after`
 * (first when null). A shared space's page takes `title`, a private one's `sealed`.
 */
export const create = replicated.mutation({
  args: {
    space: v.id("spaces"),
    parent: v.union(v.id("pages"), v.null()),
    after: v.union(v.id("pages"), v.null()),
    title: v.string(),
    sealed: v.optional(sealedTitle),
    icon: v.optional(v.string()),
  },
  returns: v.id("pages"),
  handler: async (ctx, { space, parent, after, title, sealed, icon }) => {
    const writer = await member(ctx, space, "editor");
    const row = await ctx.db.get(space);
    if (row === null) throw new ConvexError({ code: "NOT_FOUND", id: space });
    if (row.kind === "private" ? title !== "" : sealed !== undefined)
      throw new ConvexError({ code: "SEALED", field: "title" });
    const id = await ctx.db.insert("pages", {
      space,
      title,
      ...(sealed === undefined ? {} : { sealed }),
      ...(icon === undefined ? {} : { icon }),
      updatedAt: readTime(),
      editedBy: writer.user,
    });
    await ctx.db.insert("meta", { space, page: id, tags: [] });
    await ctx.db.insert("orders", { space, page: id, blocks: [] });
    await ctx.db.patch(space, { pages: added(row.pages, id, parent, after) });
    return id;
  },
});

/**
 * A keystroke in a shared page's title: the title changed from `base`, the text the editor showed,
 * to `title`, laid onto the title as this run reads it (`lib/title.ts`, `rebase`). The engine
 * writes what changed, and merges it with every concurrent edit.
 */
export const editTitle = replicated.mutation({
  args: { id: v.id("pages"), title: v.string(), base: v.optional(v.string()) },
  returns: v.null(),
  handler: async (ctx, { id, title, base }) => {
    const { page, writer } = await reached(ctx, id, "editor");
    if ((await kind(ctx, page.space)) === "private")
      throw new ConvexError({ code: "SEALED", field: "title" });
    await ctx.db.patch(id, {
      title: rebase(page.title, base, title),
      updatedAt: readTime(),
      editedBy: writer.user,
    });
    return null;
  },
});

/** A private page's title, sealed: the head run decides between two concurrent ones. */
export const sealTitle = replicated.mutation({
  args: { space: v.id("spaces"), id: v.id("pages"), sealed: sealedTitle },
  returns: v.null(),
  handler: async (ctx, { space, id, sealed }) => {
    const { page, writer } = await reached(ctx, id, "editor");
    if (page.space !== space) throw new ConvexError({ code: "NOT_FOUND", id });
    await ctx.db.patch(id, { sealed, updatedAt: readTime(), editedBy: writer.user });
    return null;
  },
});

/** A page's icon, an emoji, or none. */
export const update = replicated.mutation({
  args: { id: v.id("pages"), icon: v.union(v.string(), v.null()) },
  returns: v.null(),
  handler: async (ctx, { id, icon }) => {
    const { writer } = await reached(ctx, id, "editor");
    await ctx.db.patch(id, {
      icon: icon ?? undefined,
      updatedAt: readTime(),
      editedBy: writer.user,
    });
    return null;
  },
});

async function metaOf(ctx: MutationCtx, page: PageId) {
  const meta = await ctx.db
    .query("meta")
    .withIndex("by_page", (q) => q.eq("page", page))
    .unique();
  if (meta === null) throw new ConvexError({ code: "NOT_FOUND", id: page });
  return meta;
}

/**
 * Adds or removes one tag. The set is written as a plain value; the engine authors the membership
 * change, so tags added on different devices are all kept.
 */
export const tag = replicated.mutation({
  args: { id: v.id("pages"), tag: v.string(), present: v.boolean() },
  returns: v.null(),
  handler: async (ctx, args) => {
    await reach(ctx, args.id, "editor");
    const tag = args.tag.trim().toLowerCase();
    if (tag.length === 0 || tag.length > TAG_LENGTH)
      throw new ConvexError({ code: "INVALID_TAG", length: TAG_LENGTH });
    const meta = await metaOf(ctx, args.id);
    const tags = meta.tags.filter((held) => held !== tag);
    await ctx.db.patch(meta._id, { tags: args.present ? [...tags, tag] : tags });
    return null;
  },
});

/**
 * Locks or unlocks a page. A locked page refuses every block write (`blocks.ts`): a device that
 * edited it offline, unaware another locked it, keeps its edit as a `rejected` revision.
 */
export const lock = replicated.mutation({
  args: { id: v.id("pages"), locked: v.boolean() },
  returns: v.null(),
  handler: async (ctx, { id, locked }) => {
    await reach(ctx, id, "editor");
    const meta = await metaOf(ctx, id);
    await ctx.db.patch(meta._id, { locked: locked || undefined });
    return null;
  },
});

/** Drag in the sidebar: the page, with its subpages, under `parent` after `after`. */
export const move = replicated.mutation({
  args: {
    id: v.id("pages"),
    parent: v.union(v.id("pages"), v.null()),
    after: v.union(v.id("pages"), v.null()),
  },
  returns: v.null(),
  handler: async (ctx, { id, parent, after }) => {
    const page = await reach(ctx, id, "editor");
    const space = await ctx.db.get(page.space);
    if (space === null) throw new ConvexError({ code: "NOT_FOUND", id: page.space });
    await ctx.db.patch(space._id, { pages: moved(space.pages, id, parent, after) });
    return null;
  },
});

/**
 * Moves a page and its subpages to the trash: each keeps its place in the tree, so a restore puts
 * it back where it was, and the deployment deletes it after {@link RETENTION_MS} unless restored.
 */
export const trash = replicated.mutation({
  args: { id: v.id("pages") },
  returns: v.null(),
  handler: async (ctx, { id }) => {
    const page = await reach(ctx, id, "editor");
    if (page.trashedAt !== undefined) return null;
    const space = await ctx.db.get(page.space);
    if (space === null) throw new ConvexError({ code: "NOT_FOUND", id: page.space });
    const trashedAt = readTime();
    for (const under of beneath(space.pages, id)) {
      const row = await ctx.db.get(under);
      if (row !== null && row.trashedAt === undefined) await ctx.db.patch(under, { trashedAt });
    }
    await ctx.scheduler.runAfter(RETENTION_MS, internal.pages.expire, { id, trashedAt });
    return null;
  },
});

/** Takes a page, and the subpages trashed with it, out of the trash. */
export const restore = replicated.mutation({
  args: { id: v.id("pages") },
  returns: v.null(),
  handler: async (ctx, { id }) => {
    const page = await reach(ctx, id, "editor");
    if (page.trashedAt === undefined) return null;
    const space = await ctx.db.get(page.space);
    if (space === null) throw new ConvexError({ code: "NOT_FOUND", id: page.space });
    for (const under of beneath(space.pages, id)) {
      const row = await ctx.db.get(under);
      if (row !== null && row.trashedAt === page.trashedAt)
        await ctx.db.patch(under, { trashedAt: undefined });
    }
    return null;
  },
});

/**
 * Deletes a page and its subpages from the tree and their rows; their blocks, files, comments and
 * savepoints follow in the deployment's {@link sweep}.
 */
async function purged(ctx: MutationCtx, page: Page): Promise<void> {
  const space = await ctx.db.get(page.space);
  if (space === null) throw new ConvexError({ code: "NOT_FOUND", id: page.space });
  const gone = beneath(space.pages, page._id);
  await ctx.db.patch(space._id, { pages: dropped(space.pages, gone) });
  for (const id of gone) {
    for await (const meta of ctx.db.query("meta").withIndex("by_page", (q) => q.eq("page", id)))
      await ctx.db.delete(meta._id);
    if ((await ctx.db.get(id)) !== null) await ctx.db.delete(id);
  }
  await ctx.scheduler.runAfter(0, internal.pages.sweep, { pages: [...gone] });
}

/** Delete forever: a trashed page and its subpages. */
export const purge = replicated.mutation({
  args: { id: v.id("pages") },
  returns: v.null(),
  handler: async (ctx, { id }) => {
    const page = await reach(ctx, id, "editor");
    if (page.trashedAt === undefined) throw new ConvexError({ code: "NOT_TRASHED", id });
    await purged(ctx, page);
    return null;
  },
});

/** The trash's end: a page still trashed since `trashedAt` is deleted for good. */
export const expire = replicated.internalMutation({
  args: { id: v.id("pages"), trashedAt: v.number() },
  returns: v.null(),
  handler: async (ctx, { id, trashedAt }) => {
    const page = await ctx.db.get(id);
    if (page !== null && page.trashedAt === trashedAt) await purged(ctx, page);
    return null;
  },
});

/**
 * Deletes the first page's blocks, orders, files, comments and savepoints, then schedules itself
 * for the rest: one page's rows a transaction.
 */
export const sweep = replicated.internalMutation({
  args: { pages: v.array(v.id("pages")) },
  returns: v.null(),
  handler: async (ctx, { pages }) => {
    const [page, ...rest] = pages;
    if (page === undefined) return null;
    for await (const row of ctx.db.query("blocks").withIndex("by_page", (q) => q.eq("page", page)))
      await ctx.db.delete(row._id);
    for await (const row of ctx.db
      .query("orders")
      .withIndex("by_page_and_parent", (q) => q.eq("page", page)))
      await ctx.db.delete(row._id);
    for await (const row of ctx.db.query("files").withIndex("by_page", (q) => q.eq("page", page))) {
      await ctx.storage.delete("file" in row ? row.file : row.sealed);
      await ctx.db.delete(row._id);
    }
    for await (const row of ctx.db
      .query("comments")
      .withIndex("by_page", (q) => q.eq("page", page)))
      await ctx.db.delete(row._id);
    for await (const row of ctx.db
      .query("savedBlocks")
      .withIndex("by_page_and_revId", (q) => q.eq("page", page)))
      await ctx.db.delete(row._id);
    for await (const row of ctx.db
      .query("savedOrders")
      .withIndex("by_page_and_revId", (q) => q.eq("page", page)))
      await ctx.db.delete(row._id);
    if (rest.length > 0) await ctx.scheduler.runAfter(0, internal.pages.sweep, { pages: rest });
    return null;
  },
});

/**
 * A page's block orders, whole: its top level (the row without a `parent`) and the children of each
 * block that has had any.
 */
export const outline = replicated.query({
  args: { id: v.id("pages") },
  returns: v.array(orderRow),
  handler: async (ctx, { id }) => {
    await reach(ctx, id, "viewer");
    const rows = [];
    for await (const row of ctx.db
      .query("orders")
      .withIndex("by_page_and_parent", (q) => q.eq("page", id)))
      rows.push(row);
    return rows;
  },
});

/** A page's blocks, a page at a time: each its type, props and rich text. */
export const blocks = replicated.query({
  args: { id: v.id("pages"), paginationOpts: paginationOptsValidator },
  returns: paginationResultValidator(blockRow),
  handler: async (ctx, { id, paginationOpts }) => {
    await reach(ctx, id, "viewer");
    return await ctx.db
      .query("blocks")
      .withIndex("by_page", (q) => q.eq("page", id))
      .paginate(paginationOpts);
  },
});

/**
 * The id a block is filed under now, null once it is gone: a block this device inserted answers
 * its minted id until the insert settles, then its hosted id (`docs/spec/storage/ids.md, Settled`),
 * so an editor follows the block it made across the refile.
 */
export const block = replicated.query({
  args: { id: v.id("blocks") },
  returns: v.union(v.id("blocks"), v.null()),
  handler: async (ctx, { id }) => (await ctx.db.get(id))?._id ?? null,
});
