import {
  paginationOptsValidator,
  paginationResultValidator,
  type DocumentByName,
} from "convex/server";
import { ConvexError, type GenericId, v } from "convex/values";

import { replicated, type DataModel, type MutationCtx } from "./_embedded/blocks";
import { edited, member } from "./lib/access";
import { fits } from "./lib/room";
import { attach } from "./lib/attachments";
import { copied, cut, joined, plainRich, stripped } from "./lib/blocks";
import { mapped, marked, scalarAt, typed, type Rich } from "../lib/rich";
import { blockRow } from "./lib/rows";
import { sealedFile, sealedProps, sealedRich, sealedText, sealedValue } from "./schema";
import type { Value } from "convex/values";

type Block = DocumentByName<DataModel, "blocks">;
type Edited = ReturnType<typeof edited>;
/** A block the caller may write, and the stamp its write carries. */
type Editable = { block: Block; edited: Edited };
type BlockId = Block["_id"];
type PageId = GenericId<"pages">;
type SpaceId = GenericId<"spaces">;

// Every intent an editor sends about a page's body. A block's place is its `parent` (absent at
// the top level) and its id in that parent's `orders` row. A replay reads a collaborative order as
// the device read it, and a plain field and an index as the deployment holds them, so each write
// that takes a block from an order checks the two agree: where a concurrent writer moved the block
// first they part, and the write throws rather than leave the block in two orders or none; its
// device keeps it as a rejected revision. A structural edit reads and writes the order rows it
// changes and the blocks it moves, never the row of the block it edits under, which a keystroke
// there writes. A write that moves a block's text to another row (`split`, `merge`) or deletes it
// (`remove`) reads the text as the device read it, so it checks `stamp` first: where another
// writer changed the text unseen, acting on what the device saw would drop that writer's text, and
// it throws. Offsets an editor sends count UTF-16 units, as its native input does; a row's marks
// count scalars. With `base`, the text the editor showed, an offset follows any change made since.
//
// A block's text and props are sealed in a private space, which a handler sees only as an envelope
// (docs/spec/fields/sealed.yaml, Blind): each write computes its text in `ctx.open`, which runs on
// the member's device there and on both sides in a shared space (Opened). Its order, tree and type
// stay plain and merge as a shared block's do. A text sent with a call is a sealed argument, sealed
// to `space` (Call).

const kindValidator = { type: v.string(), props: sealedProps };

/**
 * An order a block sits in: the page's top level, or a block's children. `above` is the parent's
 * own parent; `write` makes the row with a parent's first child.
 */
type Level = {
  ids: BlockId[];
  above: BlockId | undefined;
  write: (ids: BlockId[]) => Promise<unknown>;
};

function missing(id: string): ConvexError<{ code: string; id: string }> {
  return new ConvexError({ code: "NOT_FOUND", id });
}

function moved(id: string): ConvexError<{ code: string; id: string }> {
  return new ConvexError({ code: "MOVED", id });
}

/**
 * Throws unless the caller may edit `page` of `space`: an editor of the space, the page unlocked.
 * The page is found by its `meta` row, which exists exactly while it does: the page's own row
 * carries its title, which a keystroke there writes.
 */
async function live(ctx: MutationCtx, space: SpaceId, page: PageId): Promise<Edited> {
  const writer = await member(ctx, space, "editor");
  const meta = await ctx.db
    .query("meta")
    .withIndex("by_page", (q) => q.eq("page", page))
    .unique();
  if (meta === null || meta.space !== space) throw missing(page);
  if (meta.locked === true) throw new ConvexError({ code: "LOCKED", id: page });
  return edited(writer);
}

/**
 * The block its creating client keyed `key`, as every write names a block: the key it made the
 * block under, so a write called while the block's insert is still to land names it as it will
 * stand (`schema.ts`, blocks). Each caller checks the row it finds as it would one named by id.
 */
async function keyed(ctx: MutationCtx, key: string): Promise<Block | null> {
  return await ctx.db
    .query("blocks")
    .withIndex("by_key", (q) => q.eq("key", key))
    .unique();
}

/**
 * The block, once its page is one the caller may edit, and the stamp a write of it carries; with
 * `space`, the space a call sealed its text to, which must be the block's.
 */
async function editable(ctx: MutationCtx, key: string, space?: SpaceId): Promise<Editable> {
  const block = await keyed(ctx, key);
  if (block === null || (space !== undefined && block.space !== space)) throw missing(key);
  return { block, edited: await live(ctx, block.space, block.page) };
}

/** The block, which must be in `page`. */
async function sibling(ctx: MutationCtx, key: string, page: PageId) {
  const block = await keyed(ctx, key);
  if (block === null || block.page !== page) throw missing(key);
  return block;
}

/** The parent `key` names in `page`, the body when null. */
async function under(ctx: MutationCtx, key: string | null, page: PageId) {
  return key === null ? undefined : (await sibling(ctx, key, page))._id;
}

/** The block a new one goes after, first when null: one no longer there has moved. */
async function following(ctx: MutationCtx, key: string | null): Promise<BlockId | null> {
  if (key === null) return null;
  const block = await keyed(ctx, key);
  if (block === null) throw moved(key);
  return block._id;
}

/** The `orders` row of `parent`'s children in `page`, the top level's when `parent` is absent. */
async function row(ctx: MutationCtx, page: PageId, parent: BlockId | undefined) {
  return await ctx.db
    .query("orders")
    .withIndex("by_page_and_parent", (q) => q.eq("page", page).eq("parent", parent))
    .first();
}

/**
 * The order of `parent`'s children in `page`. Only a parent with no row yet, before its first
 * child, is read for its own place.
 */
async function level(ctx: MutationCtx, page: PageId, parent: BlockId | undefined): Promise<Level> {
  const found = await row(ctx, page, parent);
  if (found !== null)
    return {
      ids: [...found.blocks],
      above: found.above,
      write: (ids) => ctx.db.patch(found._id, { blocks: ids }),
    };
  if (parent === undefined) throw missing(page);
  const block = await ctx.db.get(parent);
  if (block === null || block.page !== page) throw missing(parent);
  return {
    ids: [],
    above: block.parent,
    write: (ids) =>
      ctx.db.insert("orders", {
        space: block.space,
        page,
        parent,
        ...(block.parent === undefined ? {} : { above: block.parent }),
        blocks: ids,
      }),
  };
}

/** Convex's longest array (docs.convex.dev/production/state/limits), so an order row's longest. */
const ITEMS = 8192;

/** `ids` with `id` placed after `after`, or first when `after` is null. */
function placed(ids: readonly BlockId[], id: BlockId, after: BlockId | null): BlockId[] {
  if (ids.length >= ITEMS) throw new ConvexError({ code: "FULL", id });
  const at = after === null ? 0 : ids.indexOf(after) + 1;
  if (at === 0 && after !== null) throw moved(after);
  return [...ids.slice(0, at), id, ...ids.slice(at)];
}

/** The order `block` sits in, which must hold it. */
async function home(ctx: MutationCtx, block: Block): Promise<Level> {
  const found = await level(ctx, block.page, block.parent);
  if (!found.ids.includes(block._id)) throw moved(block._id);
  return found;
}

/**
 * The blocks whose `parent` is `id`, as the deployment holds them: as many as its `orders` row
 * lists, which a Convex array holds at most 8,192 of (docs.convex.dev/production/state/limits).
 */
async function children(ctx: MutationCtx, id: BlockId): Promise<Block[]> {
  const found: Block[] = [];
  for await (const child of ctx.db
    .query("blocks")
    .withIndex("by_parent", (q) => q.eq("parent", id)))
    found.push(child);
  return found;
}

/** The children `block` lists, as the device read them. */
async function listed(ctx: MutationCtx, block: Block): Promise<BlockId[]> {
  return (await row(ctx, block.page, block._id))?.blocks ?? [];
}

/** Throws when `parent` is `id` or beneath it, walking up through the order rows. */
async function outside(ctx: MutationCtx, page: PageId, id: BlockId, parent: BlockId | undefined) {
  for (let at = parent; at !== undefined; at = (await level(ctx, page, at)).above) {
    if (at === id) throw new ConvexError({ code: "CYCLE", id });
  }
}

/** `id`'s parent becomes `parent`, in its row and as its children's order row names it. */
async function reparent(
  ctx: MutationCtx,
  page: PageId,
  id: BlockId,
  parent: BlockId | undefined,
): Promise<void> {
  await ctx.db.patch(id, { parent });
  const own = await row(ctx, page, id);
  if (own !== null) await ctx.db.patch(own._id, { above: parent });
}

/** Throws when another writer changed the block's text since the device read it. */
function seen(block: Block): void {
  if (block.stamp !== block.seen.stamp) throw moved(block._id);
}

/** Places `block` after `after` under `parent`, taking it from the order it sits in. */
async function relocate(
  ctx: MutationCtx,
  block: Block,
  parent: BlockId | undefined,
  after: BlockId | null,
): Promise<void> {
  const from = await home(ctx, block);
  if (parent === block.parent) {
    await from.write(
      placed(
        from.ids.filter((id) => id !== block._id),
        block._id,
        after,
      ),
    );
    return;
  }
  await outside(ctx, block.page, block._id, parent);
  const to = await level(ctx, block.page, parent);
  if (to.ids.includes(block._id)) throw moved(block._id);
  await from.write(from.ids.filter((id) => id !== block._id));
  await to.write(placed(to.ids, block._id, after));
  await reparent(ctx, block.page, block._id, parent);
}

/**
 * Deletes `block` and every block beneath it, each as the device saw it: a block another writer
 * edited or moved beneath it unseen is kept, and the write throws. One transaction, so that check
 * holds for the whole subtree: one larger than Convex's limits hold is refused whole ({@link fits}).
 */
async function drop(ctx: MutationCtx, block: Block): Promise<void> {
  await fits(ctx, block._id);
  seen(block);
  const own = await row(ctx, block.page, block._id);
  const listed = new Set(own?.blocks);
  for await (const child of ctx.db
    .query("blocks")
    .withIndex("by_parent", (q) => q.eq("parent", block._id))) {
    if (!listed.has(child._id)) throw moved(child._id);
    await drop(ctx, child);
  }
  await fits(ctx, block._id);
  if (own !== null) await ctx.db.delete(own._id);
  await ctx.db.delete(block._id);
}

/** The children `block` leaves to the block it merges into: those it listed and holds, then any new. */
async function orphans(ctx: MutationCtx, block: Block): Promise<BlockId[]> {
  const shown = await listed(ctx, block);
  const held = (await children(ctx, block._id)).map((child) => child._id);
  const holds = new Set(held);
  const shows = new Set(shown);
  return [
    ...shown.filter((child) => holds.has(child)),
    ...held.filter((child) => !shows.has(child)),
  ];
}

/**
 * Merges `block` into `into`: `block`'s children follow `into`'s own, in `block`'s place when it was
 * one of them, and `block` leaves its order and the page. One write a child, as many as one order
 * row lists, at most Convex's 8,192 ({@link ITEMS}); `FULL`, writing nothing, when `into`'s order
 * would hold more.
 */
async function absorb(ctx: MutationCtx, block: Block, into: Block): Promise<void> {
  await outside(ctx, block.page, block._id, into._id);
  const order = await home(ctx, block);
  const left = await orphans(ctx, block);
  const own = block.parent === into._id ? order : await level(ctx, block.page, into._id);
  const at = own.ids.indexOf(block._id);
  const merged =
    at >= 0 ? [...own.ids.slice(0, at), ...left, ...own.ids.slice(at + 1)] : [...own.ids, ...left];
  if (merged.length > ITEMS) throw new ConvexError({ code: "FULL", id: into._id });
  if (at >= 0 || left.length > 0) await own.write(merged);
  if (block.parent !== into._id)
    await order.write(order.ids.filter((child) => child !== block._id));
  for (const child of left) await reparent(ctx, block.page, child, into._id);
  const gone = await row(ctx, block.page, block._id);
  if (gone !== null) await ctx.db.delete(gone._id);
  await ctx.db.delete(block._id);
}

/** A block row, whole, as the device holds it: a private block's text and props opened for its reader. */
export const get = replicated.query({
  args: { id: v.id("blocks") },
  returns: v.union(blockRow, v.null()),
  handler: async (ctx, { id }) => {
    const block = await ctx.db.get(id);
    if (block === null) return null;
    await member(ctx, block.space, "viewer");
    return block;
  },
});

/**
 * A space's blocks whose text matches `query`, most relevant first, a page at a time, each naming
 * its page. A private space's text is sealed and matches nothing here.
 */
export const search = replicated.query({
  args: { space: v.id("spaces"), query: v.string(), paginationOpts: paginationOptsValidator },
  returns: paginationResultValidator(blockRow),
  handler: async (ctx, { space, query, paginationOpts }) => {
    await member(ctx, space, "viewer");
    return await ctx.db
      .query("blocks")
      .withSearchIndex("search_text", (q) => q.search("text", query).eq("space", space))
      .paginate(paginationOpts);
  },
});

/**
 * A block's rich text as the editor shows it, written whole: the engine writes what changed. The
 * marks are the editor's; a character typed beside a mark is unmarked unless they mark it
 * (`docs/spec/fields/conflicts.yaml, Marks`).
 */
export const edit = replicated.mutation({
  args: { space: v.id("spaces"), block: v.string(), content: sealedRich },
  returns: v.null(),
  handler: async (ctx, { space, block: named, content }) => {
    const { block, edited } = await editable(ctx, named, space);
    const next = await ctx.open([content], ([written]) => written);
    await ctx.db.patch(block._id, { content: next, ...copied(block, plainRich(next)), ...edited });
    return null;
  },
});

/**
 * A keystroke: the block's input changed from `base`, the text it showed, to `text`, laid onto the
 * text as this run reads it. Each keystroke is its own call, made as it is typed: the client runs
 * a device's calls in the order they were made, so each reads every keystroke before it, and the
 * editor holds no text of its own to write.
 */
export const type = replicated.mutation({
  args: {
    space: v.id("spaces"),
    block: v.string(),
    text: sealedText,
    base: v.optional(sealedText),
  },
  returns: v.null(),
  handler: async (ctx, { space, block: named, text, base }) => {
    const { block, edited } = await editable(ctx, named, space);
    const content = await ctx.open([block.content, base, text], ([current, shown, next]) =>
      typed(current, shown, next),
    );
    await ctx.db.patch(block._id, { content, ...copied(block, plainRich(content)), ...edited });
    return null;
  },
});

/**
 * `key` set to `value` over the UTF-16 offsets `from` to `to` of `base`, the text the editor
 * showed, or cleared there on `null`: the offsets follow any change made since.
 */
export const mark = replicated.mutation({
  args: {
    space: v.id("spaces"),
    block: v.string(),
    from: v.number(),
    to: v.number(),
    key: v.string(),
    value: sealedValue,
    base: v.optional(sealedText),
  },
  returns: v.null(),
  handler: async (ctx, { space, block: named, from, to, key, value, base }) => {
    const { block, edited } = await editable(ctx, named, space);
    const apply = (current: Rich, shown: string | undefined, held: Value): Rich => {
      const { text, marks } = current;
      const [start, end] = [from, to].map((at) => scalarAt(text, mapped(text, shown, at)));
      return { text, marks: marked(marks, start ?? 0, end ?? 0, key, held) };
    };
    const content = await ctx.open([block.content, base, value], ([current, shown, held]) =>
      apply(current, shown, held),
    );
    await ctx.db.patch(block._id, { content, ...copied(block, plainRich(content)), ...edited });
    return null;
  },
});

/** A block's type and props: a heading's level, a to-do's `checked`, a code block's language. */
export const set = replicated.mutation({
  args: { block: v.string(), ...kindValidator },
  returns: v.null(),
  handler: async (ctx, { block: named, type, props }) => {
    const { block, edited } = await editable(ctx, named);
    await ctx.db.patch(block._id, { type, props, ...edited });
    return null;
  },
});

/**
 * A markdown shortcut or a slash command: the block becomes `type` with `props`, and `strip`, the
 * prefix typed to ask for it (`# `, `- `, `[] `, `/heading`), leaves the start of its text.
 */
export const convert = replicated.mutation({
  args: { space: v.id("spaces"), block: v.string(), ...kindValidator, strip: sealedText },
  returns: v.null(),
  handler: async (ctx, { space, block: named, type, props, strip }) => {
    const { block, edited } = await editable(ctx, named, space);
    const content = await ctx.open(
      [block.content, strip],
      ([current, prefix]) => stripped(current, prefix) ?? current,
    );
    await ctx.db.patch(block._id, {
      type,
      props,
      content,
      ...copied(block, plainRich(content)),
      ...edited,
    });
    return null;
  },
});

/**
 * A new block of `text` in `page` under `parent` (the body when null), after `after` (first when
 * null). Its marks are a later write: a rich text's insert seeds characters alone
 * (`docs/spec/fields/kinds.yaml, Rich`). In a private space its text and props are sealed.
 */
export const insert = replicated.mutation({
  args: {
    space: v.id("spaces"),
    page: v.id("pages"),
    parent: v.union(v.string(), v.null()),
    after: v.union(v.string(), v.null()),
    key: v.string(),
    ...kindValidator,
    text: sealedText,
  },
  returns: v.id("blocks"),
  handler: async (ctx, { space, page, parent: above, after: before, key, type, props, text }) => {
    const edited = await live(ctx, space, page);
    const parent = await under(ctx, above, page);
    const after = await following(ctx, before);
    const order = await level(ctx, page, parent);
    const content = await ctx.open([text], ([typed]) => ({ text: typed, marks: [] }));
    const id = await ctx.db.insert("blocks", {
      space,
      page,
      ...(parent === undefined ? {} : { parent }),
      key,
      type,
      props,
      content,
      text: plainRich(content)?.text ?? "",
      seen: {},
      ...edited,
    });
    await order.write(placed(order.ids, id, after));
    return id;
  },
});

/**
 * A stored file attached to `page` (as `files:attach` attaches it) under `token` and placed as an
 * `image` or `file` block under `parent` after `after`, its props BlockNote's, beside the pixel size
 * so it never reflows, its `url` the file's path by `token`. In a private space the file is posted
 * to an upload URL and named here, which seals it, and its props are sealed: its bytes upload only
 * once this call names them, as ciphertext (docs/spec/fields/sealed.yaml, File).
 */
export const image = replicated.mutation({
  args: {
    space: v.id("spaces"),
    page: v.id("pages"),
    parent: v.union(v.string(), v.null()),
    after: v.union(v.string(), v.null()),
    key: v.string(),
    token: v.string(),
    file: sealedFile,
    type: v.union(v.literal("image"), v.literal("file")),
    props: sealedProps,
  },
  returns: v.id("blocks"),
  handler: async (
    ctx,
    { space, page, parent: above, after: before, key, token, file, type, props },
  ) => {
    const edited = await live(ctx, space, page);
    const parent = await under(ctx, above, page);
    const after = await following(ctx, before);
    const order = await level(ctx, page, parent);
    await attach(ctx, { space, page, token, file });
    const id = await ctx.db.insert("blocks", {
      space,
      page,
      ...(parent === undefined ? {} : { parent }),
      key,
      type,
      props,
      content: await ctx.open([props], () => ({ text: "", marks: [] })),
      text: "",
      seen: {},
      ...edited,
    });
    await order.write(placed(order.ids, id, after));
    return id;
  },
});

/**
 * Enter at the UTF-16 offset `at` of the text the editor showed (`base`): the block keeps its text
 * before it and its children; a new sibling after it, of `next`'s type, holds the rest as plain
 * text. The rest's marks are the client's following `edit` of the new block, since an insert
 * carries no marks.
 */
export const split = replicated.mutation({
  args: {
    space: v.id("spaces"),
    block: v.string(),
    at: v.number(),
    key: v.string(),
    ...kindValidator,
    base: v.optional(sealedText),
  },
  returns: v.id("blocks"),
  handler: async (ctx, { space, block: named, at, key, type, props, base }) => {
    const { block, edited } = await editable(ctx, named, space);
    const id = block._id;
    seen(block);
    const order = await home(ctx, block);
    const head = await ctx.open(
      [block.content, base],
      ([current, shown]) => cut(current, at, shown).head,
    );
    const tail = await ctx.open([block.content, base], ([current, shown]) => ({
      text: cut(current, at, shown).tail.text,
      marks: [],
    }));
    await ctx.db.patch(id, { content: head, ...copied(block, plainRich(head)), ...edited });
    const created = await ctx.db.insert("blocks", {
      space,
      page: block.page,
      ...(block.parent === undefined ? {} : { parent: block.parent }),
      key,
      type,
      props,
      content: tail,
      text: plainRich(tail)?.text ?? "",
      seen: {},
      ...edited,
    });
    await order.write(placed(order.ids, created, id));
    return created;
  },
});

/**
 * Backspace at a block's start: its text and marks join the end of `into`'s, its children follow
 * `into`'s (in its place when it was one of them), and it leaves its order and the page.
 */
export const merge = replicated.mutation({
  args: { block: v.string(), into: v.string() },
  returns: v.null(),
  handler: async (ctx, { block: named, into: kept }) => {
    const { block, edited } = await editable(ctx, named);
    seen(block);
    const target = await sibling(ctx, kept, block.page);
    const into = target._id;
    if (into === block._id) throw moved(block._id);
    const content = await ctx.open([target.content, block.content], ([kept, taken]) =>
      joined(kept, taken),
    );
    await ctx.db.patch(into, { content, ...copied(target, plainRich(content)), ...edited });
    await absorb(ctx, block, target);
    return null;
  },
});

/** Drag: the block, with its children, under `parent` (the body when null) after `after` (first when null). */
export const move = replicated.mutation({
  args: {
    block: v.string(),
    parent: v.union(v.string(), v.null()),
    after: v.union(v.string(), v.null()),
  },
  returns: v.null(),
  handler: async (ctx, { block: named, parent, after }) => {
    const { block } = await editable(ctx, named);
    await relocate(ctx, block, await under(ctx, parent, block.page), await following(ctx, after));
    return null;
  },
});

/** Tab: the block becomes the last child of the block before it; the first of its order stays (`false`). */
export const indent = replicated.mutation({
  args: { block: v.string() },
  returns: v.boolean(),
  handler: async (ctx, { block: named }) => {
    const { block } = await editable(ctx, named);
    const order = await home(ctx, block);
    const before = order.ids[order.ids.indexOf(block._id) - 1];
    if (before === undefined) return false;
    const under = await level(ctx, block.page, before);
    await relocate(ctx, block, before, under.ids.at(-1) ?? null);
    return true;
  },
});

/** Shift-Tab: the block follows its parent in its parent's order; a top-level block stays (`false`). */
export const outdent = replicated.mutation({
  args: { block: v.string() },
  returns: v.boolean(),
  handler: async (ctx, { block: named }) => {
    const { block } = await editable(ctx, named);
    if (block.parent === undefined) return false;
    const order = await home(ctx, block);
    await relocate(ctx, block, order.above, block.parent);
    return true;
  },
});

/** Deletes the blocks and everything beneath them, each leaving its order. */
export const remove = replicated.mutation({
  args: { blocks: v.array(v.string()) },
  returns: v.null(),
  handler: async (ctx, { blocks }) => {
    for (const named of blocks) {
      if ((await keyed(ctx, named)) === null) continue;
      const { block } = await editable(ctx, named);
      const order = await home(ctx, block);
      await order.write(order.ids.filter((child) => child !== block._id));
      await drop(ctx, block);
    }
    return null;
  },
});
