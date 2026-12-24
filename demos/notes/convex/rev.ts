import { revisionRowValidator } from "@estifanos-sh/convex-embedded/values";
import { paginationOptsValidator } from "convex/server";
import { ConvexError, type GenericId, type Infer, v } from "convex/values";

import { internal } from "./_generated/api";
import { replicated, revisions, type QueryCtx } from "./_embedded/rev";
import { member, membership } from "./lib/access";
import { discard, restore as restored, save } from "./lib/saved";
import { savedProps, savedRich, tableRows } from "./schema";

export const experimental_reuseContext = true;

const history = revisions("pages");
const blocked = revisions("blocks");

/** A revision as a result: its row named by the table's id, so a replay maps it as the device's. */
const revisionResult = v.object({ ...revisionRowValidator.fields, rowId: v.id("pages") });

/** The page, or null where it is gone or its caller is no longer a member of its space. */
async function readable(ctx: QueryCtx, id: GenericId<"pages">) {
  const page = await ctx.db.get(id);
  return page === null || (await membership(ctx, page.space)) === null ? null : page;
}

/** What a page of one page's revisions is read by. */
const paged = { id: v.id("pages"), paginationOpts: paginationOptsValidator };

/** The page's space, once the caller holds `role` in it. */
async function reach(ctx: QueryCtx, id: GenericId<"pages">, role: "viewer" | "editor") {
  const page = await ctx.db.get(id);
  if (page === null) throw new ConvexError({ code: "NOT_FOUND", id });
  await member(ctx, page.space, role);
  return page.space;
}

export const get = replicated.query({
  args: { id: v.id("pages"), revId: v.string() },
  returns: v.union(revisionResult, v.null()),
  handler: async (ctx, { id, revId }) => {
    await reach(ctx, id, "viewer");
    return await history.get(ctx, id, revId);
  },
});

/** A page's revisions, newest first: its savepoints, and every write of it that was refused. */
export const list = replicated.query({
  args: paged,
  handler: async (ctx, { id, paginationOpts }) => {
    await reach(ctx, id, "viewer");
    return await history.list(ctx, id, paginationOpts);
  },
});

/**
 * A block's revisions of the page, newest first: each write of it that was refused. A revision of
 * a block the page holds is the page's, and one of a block gone is where its value names the page:
 * a refused write of a co-member's block keeps only what it wrote, which may name no page.
 */
export const block = replicated.query({
  args: { ...paged, block: v.id("blocks") },
  handler: async (ctx, { id, block, paginationOpts }) => {
    await reach(ctx, id, "viewer");
    const held = await ctx.db.get(block);
    if (held !== null && held.page !== id) throw new ConvexError({ code: "NOT_FOUND", id: block });
    const listed = await blocked.list(ctx, block, paginationOpts);
    return {
      ...listed,
      page: listed.page.filter((revision) => held !== null || revision.value?.page === id),
    };
  },
});

/**
 * The page's newest revision across its row and its blocks' rows, null when it has none. A block
 * write the deployment refused (one a lock turned away) is kept as a `rejected` revision of the
 * block's row, never the page's; the block's revisions are scoped to its page (`e.scope` in the
 * schema), so the page reads its blocks' newest in one range however many blocks it holds.
 */
export const newest = replicated.query({
  args: { id: v.id("pages") },
  returns: v.union(revisionRowValidator, v.null()),
  handler: async (ctx, { id }) => {
    await reach(ctx, id, "viewer");
    const page = (await history.list(ctx, id, { cursor: null, numItems: 1 })).page[0] ?? null;
    const block = await blocked.scoped(ctx, id);
    if (page === null || (block !== null && block.createdAt > page.createdAt)) return block;
    return page;
  },
});

/** A block a savepoint kept, at its depth in the page as it read then. */
const savedBlock = v.object({
  block: v.id("blocks"),
  depth: v.number(),
  key: v.string(),
  type: v.string(),
  content: savedRich,
  props: savedProps,
  table: v.optional(tableRows),
});
type Saved = Infer<typeof savedBlock>;

/**
 * The body a savepoint kept, its blocks in reading order. A private block's text and props are
 * its envelope, sealed for `blocks` and copied whole, so it opens there alone
 * (docs/spec/fields/sealed.yaml, Bound).
 */
export const blocks = replicated.query({
  args: { id: v.id("pages"), revId: v.string() },
  returns: v.array(savedBlock),
  handler: async (ctx, { id, revId }) => {
    await reach(ctx, id, "viewer");
    const levels = new Map<
      GenericId<"blocks"> | null,
      (Omit<Saved, "depth"> & { order: string })[]
    >();
    for await (const row of ctx.db
      .query("savedBlocks")
      .withIndex("by_page_and_revId", (q) => q.eq("page", id).eq("revId", revId))) {
      const level = levels.get(row.parent ?? null) ?? [];
      level.push({
        block: row.block,
        order: row.order,
        key: row.key,
        type: row.type,
        content: row.content,
        props: row.props,
        ...(row.table === undefined ? {} : { table: row.table }),
      });
      levels.set(row.parent ?? null, level);
    }
    const read: Saved[] = [];
    const walk = (parent: GenericId<"blocks"> | null, depth: number): void => {
      const level = levels.get(parent) ?? [];
      level.sort((left, right) => (left.order < right.order ? -1 : 1));
      for (const { order: _, ...value } of level) {
        read.push({ ...value, depth });
        walk(value.block, depth + 1);
      }
    };
    walk(null, 0);
    return read;
  },
});

export const remove = replicated.mutation({
  args: { id: v.id("pages"), revId: v.string() },
  returns: v.null(),
  handler: async (ctx, { id, revId }) => {
    await reach(ctx, id, "editor");
    await ctx.scheduler.runAfter(0, internal.rev.discarded, { id, revId });
    return await history.remove(ctx, id, revId);
  },
});

/** Deletes what a removed savepoint kept, a batch a transaction (`lib/saved.ts`, `discard`). */
export const discarded = replicated.internalMutation({
  args: { id: v.id("pages"), revId: v.string() },
  returns: v.null(),
  handler: async (ctx, { id, revId }) => {
    if (!(await discard(ctx, id, revId)))
      await ctx.scheduler.runAfter(0, internal.rev.discarded, { id, revId });
    return null;
  },
});

/**
 * Saves a page and its blocks in one transaction: a revision of the page row, and each block's
 * values and order beside it, so the savepoint's rows and bytes count against Convex's limits.
 */
export const create = replicated.mutation({
  args: { id: v.id("pages") },
  returns: revisionResult,
  handler: async (ctx, { id }) => {
    await reach(ctx, id, "editor");
    const created = await history.create(ctx, id);
    await save(ctx, id, created.revId);
    return created;
  },
});

/**
 * Restores a revision of a page. A savepoint puts back every block and order it saved, one deleted
 * since under a new id, and deletes each one added since; a refused write is written again by value.
 */
export const restore = replicated.mutation({
  args: { id: v.id("pages"), revId: v.string() },
  returns: revisionResult,
  handler: async (ctx, { id, revId }) => {
    await reach(ctx, id, "editor");
    const revision = await history.restore(ctx, id, revId);
    if (revision.deleted || revision.origin !== "savepoint") return revision;
    await restored(ctx, id, revId);
    return revision;
  },
});

/**
 * Home's "Not saved" list: one card for each page (or call) where this person has refusals they
 * have not dismissed, newest first, as the newest refusal there and its place. It reads the
 * device's own revisions alone, so it answers offline as online, and costs the cards it returns
 * however many refusals stand behind one (docs/spec/mutations/revisions.yaml, Refused). A row's
 * values can hold what others wrote on a page this person has since lost, so a card never carries
 * them. The call it keeps is what this person typed: an app whose calls pass values it read, such as
 * a whole row saved back, leaves the call's `args` out too.
 */
export const unsaved = replicated.query({
  args: { paginationOpts: paginationOptsValidator },
  handler: async (ctx, { paginationOpts }) => {
    const listed = await revisions.refused.list(ctx, paginationOpts);
    return {
      ...listed,
      page: listed.page.map(({ place, refusal }) =>
        refusal.subject === "row" ? { ...refusal, place, value: undefined } : { ...refusal, place },
      ),
    };
  },
});

/**
 * A page's own card of {@link unsaved}, with what it kept, or null once nothing there is left to
 * show or its caller cannot read the page: the page's banner reads the same notice Home's card
 * does, so Dismiss clears both (docs/spec/mutations/revisions.yaml, Refused).
 */
export const notice = replicated.query({
  args: { id: v.id("pages") },
  handler: async (ctx, { id }) => {
    if ((await readable(ctx, id)) === null) return null;
    const noticed = await revisions.refused.get(ctx, id);
    return noticed === null ? null : { ...noticed.refusal, place: noticed.place };
  },
});

/**
 * Every write of this person's refused at a page, newest first, one of a block since deleted among
 * them, dismissed or not, as its History lists them (docs/spec/mutations/revisions.yaml, Refused).
 */
export const refused = replicated.query({
  args: paged,
  handler: async (ctx, { id, paginationOpts }) => {
    await reach(ctx, id, "viewer");
    const listed = await revisions.refused.at(ctx, id, paginationOpts);
    return { ...listed, page: listed.page.map((refusal) => ({ ...refusal, place: id })) };
  },
});

/**
 * The page a card of {@link unsaved} names and opens: null where it is gone or its caller is no
 * longer a member of its space, so a card never names a page its reader lost.
 */
export const page = replicated.query({
  args: { place: v.string() },
  handler: async (ctx, { place }) => {
    const id = ctx.db.normalizeId("pages", place);
    return id === null ? null : await readable(ctx, id);
  },
});

/**
 * Clears one of {@link unsaved}'s cards, named by the refusal it showed: a refusal that arrived
 * since keeps the card, and every refused write stays in its page's history.
 */
export const dismiss = replicated.mutation({
  args: { revId: v.string() },
  returns: v.null(),
  handler: async (ctx, { revId }) => await revisions.refused.remove(ctx, revId),
});
