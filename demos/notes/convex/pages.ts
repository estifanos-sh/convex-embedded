import {
  paginationOptsValidator,
  paginationResultValidator,
  type DocumentByName,
} from "convex/server";
import { ConvexError, type GenericId, v } from "convex/values";

import { components, internal } from "./_generated/api";
import {
  replicated,
  revisions,
  type DataModel,
  type MutationCtx,
  type QueryCtx,
} from "./_embedded/pages";
import { member } from "./lib/access";
import { plainText } from "./lib/blocks";
import { blockRow, editedRow, metaRow, pageRow } from "./lib/rows";
import { between } from "./lib/order";
import { fits, room, steps } from "./lib/room";
import { sealedText, sealedTitle } from "./schema";
import { read as readTime } from "./time";
import { rebase } from "../lib/title";

export const experimental_reuseContext = true;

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
 * When `page` was last written and by whom: the later of its own row's write (title, seal, icon)
 * and its last-written block's, read through `by_page_and_editedAt`, so no block write touches the
 * page's row. `by` names another member as the space's `members` row does, and is `null` for
 * `reader`'s own write or a writer no longer a member.
 */
async function lastEdit(ctx: QueryCtx, page: Page, reader: string) {
  const block = await ctx.db
    .query("blocks")
    .withIndex("by_page_and_editedAt", (q) => q.eq("page", page._id))
    .order("desc")
    .first();
  const last =
    block?.editedAt !== undefined && block.editedAt > page.updatedAt
      ? { at: block.editedAt, user: block.editedBy }
      : { at: page.updatedAt, user: page.editedBy };
  if (last.user === undefined || last.user === reader) return { at: last.at, by: null };
  const author = last.user;
  const other = await ctx.db
    .query("members")
    .withIndex("by_space_and_user", (q) => q.eq("space", page.space).eq("user", author))
    .unique();
  return { at: last.at, by: other?.name ?? null };
}

/** When the page was last written and by whom ({@link lastEdit}); `null`, as `get`'s, once it is gone. */
export const edited = replicated.query({
  args: { id: v.id("pages") },
  returns: v.union(editedRow, v.null()),
  handler: async (ctx, { id }) => {
    const page = await ctx.db.get(id);
    if (page === null) return null;
    const reader = await member(ctx, page.space, "viewer");
    return await lastEdit(ctx, page, reader.user);
  },
});

/** The pages of a space's tree under `parent` (the top level when null), in their order. */
const SIBLINGS = "by_space_and_parent_and_trashedAt_and_order";

/**
 * A space's pages outside the trash, most recently edited first, as `list` and `edits` read them,
 * and the caller's seat in it, which both check.
 */
async function listed(ctx: QueryCtx, space: GenericId<"spaces">) {
  const reader = await member(ctx, space, "viewer");
  const pages = ctx.db
    .query("pages")
    .withIndex("by_space_and_trashedAt_and_updatedAt", (q) =>
      q.eq("space", space).eq("trashedAt", undefined),
    )
    .order("desc");
  return { reader, pages };
}

/**
 * A space's pages outside the trash, most recently edited first, a page at a time. It reads only
 * the rows it returns, so a device runs it offline over its store and a co-member's new page shows
 * at once; each row's last edit, which reads blocks the list never returns, is `edits`'s
 * (docs/spec/queries/watches.yaml, Unreturned).
 */
export const list = replicated.query({
  args: { space: v.id("spaces"), paginationOpts: paginationOptsValidator },
  returns: paginationResultValidator(pageRow),
  handler: async (ctx, { space, paginationOpts }) =>
    await (await listed(ctx, space)).pages.paginate(paginationOpts),
});

/**
 * Each page of `list`'s, a page at a time in its order, with its last edit ({@link lastEdit}), so
 * a list of n pages holds one query a page of the list and not n. A held page grown past what one
 * transaction can read names as many as there is {@link room} for, until its client splits it.
 */
export const edits = replicated.query({
  args: { space: v.id("spaces"), paginationOpts: paginationOptsValidator },
  returns: paginationResultValidator(v.object({ page: v.id("pages"), ...editedRow.fields })),
  handler: async (ctx, { space, paginationOpts }) => {
    const { reader, pages } = await listed(ctx, space);
    const read = await pages.paginate(paginationOpts);
    const page = [];
    for (const row of read.page) {
      if (!(await room(ctx))) break;
      page.push({ page: row._id, ...(await lastEdit(ctx, row, reader.user)) });
    }
    return { ...read, page };
  },
});

/**
 * One level of a space's tree: the pages under `parent` (the top level when null) outside the
 * trash, in their order, a page at a time.
 */
export const children = replicated.query({
  args: {
    space: v.id("spaces"),
    parent: v.union(v.id("pages"), v.null()),
    paginationOpts: paginationOptsValidator,
  },
  returns: paginationResultValidator(pageRow),
  handler: async (ctx, { space, parent, paginationOpts }) => {
    await member(ctx, space, "viewer");
    return await ctx.db
      .query("pages")
      .withIndex(SIBLINGS, (q) =>
        q
          .eq("space", space)
          .eq("parent", parent ?? undefined)
          .eq("trashedAt", undefined),
      )
      .paginate(paginationOpts);
  },
});

/**
 * The pages above a page, the topmost first, as a breadcrumb names them: empty for a top-level
 * page, `null` once the page is gone. One read a level, as many levels as the query has
 * {@link room} for, the nearest kept when a chain is deeper.
 */
export const ancestors = replicated.query({
  args: { id: v.id("pages") },
  returns: v.union(v.array(pageRow), v.null()),
  handler: async (ctx, { id }) => {
    const page = await ctx.db.get(id);
    if (page === null) return null;
    await member(ctx, page.space, "viewer");
    const chain: Page[] = [];
    for (let at = page.parent; at !== undefined && (await room(ctx));) {
      const above = await ctx.db.get(at);
      if (above === null || above.space !== page.space) break;
      chain.push(above);
      at = above.parent;
    }
    return chain.reverse();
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

/** The last page outside the trash under `parent` in `space`, by its order. */
async function last(ctx: MutationCtx, space: GenericId<"spaces">, parent: PageId | undefined) {
  return await ctx.db
    .query("pages")
    .withIndex(SIBLINGS, (q) =>
      q.eq("space", space).eq("parent", parent).eq("trashedAt", undefined),
    )
    .order("desc")
    .first();
}

/** The page a page goes under, which must be in `space` and outside the trash. */
async function home(ctx: MutationCtx, space: GenericId<"spaces">, parent: PageId) {
  const above = await ctx.db.get(parent);
  if (above === null || above.space !== space || above.trashedAt !== undefined)
    throw new ConvexError({ code: "NOT_FOUND", id: parent });
  return above;
}

/**
 * The order key that puts a page in `space` under `parent` after its sibling `after` (first when
 * null), read from `after` and the sibling that follows it: no other row.
 */
async function placed(
  ctx: MutationCtx,
  space: GenericId<"spaces">,
  parent: PageId | null,
  after: PageId | null,
): Promise<string> {
  const under = parent ?? undefined;
  if (after === null) {
    const first = await ctx.db
      .query("pages")
      .withIndex(SIBLINGS, (q) =>
        q.eq("space", space).eq("parent", under).eq("trashedAt", undefined),
      )
      .first();
    return between(null, first?.order ?? null);
  }
  const prior = await ctx.db.get(after);
  if (
    prior === null ||
    prior.space !== space ||
    prior.parent !== under ||
    prior.trashedAt !== undefined
  )
    throw new ConvexError({ code: "MOVED", id: after });
  const next = await ctx.db
    .query("pages")
    .withIndex(SIBLINGS, (q) =>
      q.eq("space", space).eq("parent", under).eq("trashedAt", undefined).gt("order", prior.order),
    )
    .first();
  return between(prior.order, next?.order ?? null);
}

/**
 * A space's pages whose title matches `query`, most relevant first, a page at a time. A private
 * space's titles are sealed and its pages' `text` empty, so they match nothing here: the device
 * searches what it opened (`lib/workspace.ts`).
 */
export const search = replicated.query({
  args: { space: v.id("spaces"), query: v.string(), paginationOpts: paginationOptsValidator },
  returns: paginationResultValidator(pageRow),
  handler: async (ctx, { space, query, paginationOpts }) => {
    await member(ctx, space, "viewer");
    return await ctx.db
      .query("pages")
      .withSearchIndex("search_title", (q) => q.search("text", query).eq("space", space))
      .paginate(paginationOpts);
  },
});

/**
 * A new page in `space` under `parent` (a top-level page when null) after its sibling `after`
 * (first when null), its title sealed in a private space.
 */
export const create = replicated.mutation({
  args: {
    space: v.id("spaces"),
    parent: v.union(v.id("pages"), v.null()),
    after: v.union(v.id("pages"), v.null()),
    title: sealedTitle,
    icon: v.optional(v.string()),
  },
  returns: v.id("pages"),
  handler: async (ctx, { space, parent, after, title, icon }) => {
    const writer = await member(ctx, space, "editor");
    if (parent !== null) await home(ctx, space, parent);
    const order = await placed(ctx, space, parent, after);
    const named = await ctx.open([title], ([typed]) => typed);
    const id = await ctx.db.insert("pages", {
      space,
      ...(parent === null ? {} : { parent }),
      order,
      title: named,
      text: plainText(named) ?? "",
      ...(icon === undefined ? {} : { icon }),
      updatedAt: readTime(),
      editedBy: writer.user,
    });
    await ctx.db.insert("meta", { space, page: id, tags: [] });
    return id;
  },
});

/**
 * A visit to a page, counted by the sharded counter the deployment installs. The counter's tables
 * live on the deployment alone, so the deployment decides each visit: online it lands at once,
 * offline it waits for the deployment, and the device commits nothing for it
 * (`docs/spec/mutations/replay.yaml`, Deployment).
 */
export const visit = replicated.mutation({
  args: { page: v.id("pages") },
  returns: v.null(),
  handler: async (ctx, { page }) => {
    await reach(ctx, page, "viewer");
    await ctx.runMutation(components.shardedCounter.public.add, {
      name: page,
      count: 1,
      shards: 1,
    });
    return null;
  },
});

/**
 * A keystroke in a page's title: the title changed from `base`, the text the editor showed, to
 * `title`, laid onto the title as this run reads it (`lib/title.ts`, `rebase`), on the device over a
 * private space's sealed title. In a shared space the engine writes what changed and merges it with
 * every concurrent edit; in a private one the head run decides.
 */
export const editTitle = replicated.mutation({
  args: {
    space: v.id("spaces"),
    id: v.id("pages"),
    title: sealedText,
    base: v.optional(sealedText),
  },
  returns: v.null(),
  handler: async (ctx, { space, id, title, base }) => {
    const { page, writer } = await reached(ctx, id, "editor");
    if (page.space !== space) throw new ConvexError({ code: "NOT_FOUND", id });
    const next = await ctx.open([page.title, base, title], ([current, shown, typed]) =>
      rebase(current, shown, typed),
    );
    const [plain, typed] = [plainText(page.title), plainText(next)];
    await ctx.db.patch(id, {
      title: next,
      ...(plain === undefined || typed === undefined
        ? {}
        : { text: rebase(page.text, plain, typed) }),
      updatedAt: readTime(),
      editedBy: writer.user,
    });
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

/**
 * Drag in the sidebar: the page, with its subpages, under `parent` after `after`, both outside the
 * trash. It writes the page's own row; the walk up from `parent` refuses a move beneath itself, and
 * one deeper than the transaction has {@link room} to walk.
 */
export const move = replicated.mutation({
  args: {
    id: v.id("pages"),
    parent: v.union(v.id("pages"), v.null()),
    after: v.union(v.id("pages"), v.null()),
  },
  returns: v.null(),
  handler: async (ctx, { id, parent, after }) => {
    const page = await reach(ctx, id, "editor");
    if (page.trashedAt !== undefined) throw new ConvexError({ code: "NOT_FOUND", id });
    if (after === id && (page.parent ?? null) === parent) return null;
    if (parent !== null) await home(ctx, page.space, parent);
    for (let at = parent ?? undefined; at !== undefined;) {
      if (at === id) throw new ConvexError({ code: "CYCLE", id });
      await fits(ctx, id);
      const above = await ctx.db.get(at);
      if (above === null || above.space !== page.space)
        throw new ConvexError({ code: "NOT_FOUND", id: at });
      at = above.parent;
    }
    const order = await placed(ctx, page.space, parent, after);
    await ctx.db.patch(id, { parent: parent ?? undefined, order });
    return null;
  },
});

/**
 * Moves a page to the trash, and its subpages after it a batch a transaction ({@link cascade}):
 * each keeps its place in the tree, so a restore puts it back where it was, and the deployment
 * deletes it after {@link RETENTION_MS} unless restored.
 */
export const trash = replicated.mutation({
  args: { id: v.id("pages") },
  returns: v.null(),
  handler: async (ctx, { id }) => {
    const page = await reach(ctx, id, "editor");
    if (page.trashedAt !== undefined) return null;
    const trashedAt = readTime();
    await ctx.db.patch(id, { trashedAt });
    await ctx.scheduler.runAfter(0, internal.pages.cascade, { id, trashedAt });
    await ctx.scheduler.runAfter(RETENTION_MS, internal.pages.expire, { id, trashedAt });
    return null;
  },
});

/**
 * Takes a page, and the subpages trashed with it, out of the trash, back where it was: under its
 * parent unless that is in the trash too, then at the top level, and after its last sibling when a
 * page made since holds its old place.
 */
export const restore = replicated.mutation({
  args: { id: v.id("pages") },
  returns: v.null(),
  handler: async (ctx, { id }) => {
    const page = await reach(ctx, id, "editor");
    if (page.trashedAt === undefined) return null;
    const above = page.parent === undefined ? null : await ctx.db.get(page.parent);
    const parent = above === null || above.trashedAt !== undefined ? undefined : above._id;
    const taken = await ctx.db
      .query("pages")
      .withIndex(SIBLINGS, (q) =>
        q
          .eq("space", page.space)
          .eq("parent", parent)
          .eq("trashedAt", undefined)
          .eq("order", page.order),
      )
      .first();
    const order =
      parent === page.parent && taken === null
        ? page.order
        : between((await last(ctx, page.space, parent))?.order ?? null, null);
    await ctx.db.patch(id, { trashedAt: undefined, parent, order });
    await ctx.scheduler.runAfter(0, internal.pages.cascade, { id, from: page.trashedAt });
    return null;
  },
});

/**
 * Carries a trash or a restore from a page to its subpages: each subpage trashed at `from` (outside
 * the trash when absent) moves to `trashedAt` (out of the trash when absent) and carries it on to
 * its own, as many as the transaction has {@link room} for; the rest follow in another run. A page
 * whose state changed since stops it.
 */
export const cascade = replicated.internalMutation({
  args: { id: v.id("pages"), from: v.optional(v.number()), trashedAt: v.optional(v.number()) },
  returns: v.null(),
  handler: async (ctx, { id, from, trashedAt }) => {
    const page = await ctx.db.get(id);
    if (page === null || page.trashedAt !== trashedAt) return null;
    if (!(await room(ctx))) {
      await ctx.scheduler.runAfter(0, internal.pages.cascade, { id, from, trashedAt });
      return null;
    }
    for await (const child of ctx.db
      .query("pages")
      .withIndex(SIBLINGS, (q) =>
        q.eq("space", page.space).eq("parent", id).eq("trashedAt", from),
      )) {
      if (!(await room(ctx))) {
        await ctx.scheduler.runAfter(0, internal.pages.cascade, { id, from, trashedAt });
        return null;
      }
      await ctx.db.patch(child._id, { trashedAt });
      await ctx.scheduler.runAfter(0, internal.pages.cascade, { id: child._id, from, trashedAt });
    }
    return null;
  },
});

/** Deletes a page's row and its tags; its content and subpages follow ({@link sweep}). */
async function purged(ctx: MutationCtx, page: Page): Promise<void> {
  for await (const meta of ctx.db.query("meta").withIndex("by_page", (q) => q.eq("page", page._id)))
    await ctx.db.delete(meta._id);
  await ctx.db.delete(page._id);
  await ctx.scheduler.runAfter(0, internal.pages.sweep, { space: page.space, page: page._id });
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

const history = revisions("pages");

/**
 * Deletes a deleted page's blocks, files, comments, savepoints and their revisions, then
 * its subpages, each carrying the deletion on to its own, as many rows as the transaction has
 * {@link room} for; the rest follow in another run.
 */
export const sweep = replicated.internalMutation({
  args: { space: v.id("spaces"), page: v.id("pages") },
  returns: v.null(),
  handler: async (ctx, swept) => {
    const { space, page } = swept;
    if (!(await room(ctx))) return await later(ctx, swept);
    for await (const row of ctx.db.query("blocks").withIndex("by_page", (q) => q.eq("page", page)))
      if (await room(ctx)) await ctx.db.delete(row._id);
      else return await later(ctx, swept);
    if (!(await room(ctx))) return await later(ctx, swept);
    for await (const row of ctx.db.query("files").withIndex("by_page", (q) => q.eq("page", page)))
      if (await room(ctx)) {
        await ctx.storage.delete(row.file);
        await ctx.db.delete(row._id);
      } else return await later(ctx, swept);
    if (!(await room(ctx))) return await later(ctx, swept);
    for await (const row of ctx.db
      .query("comments")
      .withIndex("by_page", (q) => q.eq("page", page)))
      if (await room(ctx)) await ctx.db.delete(row._id);
      else return await later(ctx, swept);
    if (!(await room(ctx))) return await later(ctx, swept);
    for await (const row of ctx.db
      .query("savedBlocks")
      .withIndex("by_page_and_revId", (q) => q.eq("page", page)))
      if (await room(ctx)) await ctx.db.delete(row._id);
      else return await later(ctx, swept);
    // The active revision stays: Embedded's own, which `remove` refuses. A batch lists as many
    // revisions as the transaction has steps left for.
    for (let cursor: string | null = null, done = false; !done;) {
      const numItems = await steps(ctx);
      if (numItems < 1) return await later(ctx, swept);
      const listed = await history.list(ctx, page, { numItems, cursor });
      for (const revision of listed.page)
        if (revision.status === "active") continue;
        else if (await room(ctx)) await history.remove(ctx, page, revision.revId);
        else return await later(ctx, swept);
      ({ continueCursor: cursor, isDone: done } = listed);
    }
    if (!(await room(ctx))) return await later(ctx, swept);
    for await (const child of ctx.db
      .query("pages")
      .withIndex(SIBLINGS, (q) => q.eq("space", space).eq("parent", page)))
      if (await room(ctx)) await purged(ctx, child);
      else return await later(ctx, swept);
    return null;
  },
});

/** Schedules the rest of a {@link sweep} this transaction had no room for. */
async function later(
  ctx: MutationCtx,
  swept: { space: GenericId<"spaces">; page: PageId },
): Promise<null> {
  await ctx.scheduler.runAfter(0, internal.pages.sweep, swept);
  return null;
}

/**
 * One level of a page's body: the blocks under `parent` (the top level when null), in their order,
 * a page at a time. A block whose `nested` is set has a level of its own.
 */
export const blocks = replicated.query({
  args: {
    id: v.id("pages"),
    parent: v.union(v.id("blocks"), v.null()),
    paginationOpts: paginationOptsValidator,
  },
  returns: paginationResultValidator(blockRow),
  handler: async (ctx, { id, parent, paginationOpts }) => {
    await reach(ctx, id, "viewer");
    return await ctx.db
      .query("blocks")
      .withIndex("by_page_and_parent_and_order", (q) =>
        q.eq("page", id).eq("parent", parent ?? undefined),
      )
      .paginate(paginationOpts);
  },
});
