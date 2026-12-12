import {
  paginationOptsValidator,
  paginationResultValidator,
  type DocumentByName,
} from "convex/server";
import { e } from "@estifanos-sh/convex-embedded/values";
import { ConvexError, type GenericId, v } from "convex/values";

import { replicated, type DataModel, type MutationCtx } from "./_embedded/blocks";
import { edited, kind, member } from "./lib/access";
import { attach, attachmentPath } from "./lib/attachments";
import { cut, joined, stripped, written } from "./lib/blocks";
import { mapped, marked, scalarAt, typed } from "../lib/rich";
import { blockRow } from "./lib/rows";
import { sealedBlock, sealedFile } from "./schema";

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
// A private space's block holds its text and props in `sealed`, which a handler sees only as an
// envelope (docs/spec/fields/sealed.yaml, Blind): the text math runs on the device, in each
// editor, and the `sealed*` mutations here store what it computed. Its order, tree and type stay
// plain and merge as a shared block's do.

const kindValidator = { type: v.string(), props: v.record(v.string(), v.any()) };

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

/** The block, once its page is one the caller may edit, and the stamp a write of it carries. */
async function editable(ctx: MutationCtx, id: BlockId): Promise<Editable> {
  const block = await ctx.db.get(id);
  if (block === null) throw missing(id);
  return { block, edited: await live(ctx, block.space, block.page) };
}

/**
 * The block of a shared space, whose text a handler reads. A private space's block always holds
 * `sealed`, which `insert` refuses one without, so the row alone decides and a keystroke reads no
 * space row.
 */
async function open(ctx: MutationCtx, id: BlockId): Promise<Editable> {
  const found = await editable(ctx, id);
  if (found.block.sealed !== undefined) throw new ConvexError({ code: "SEALED", id });
  return found;
}

/** The block of the private space `space`, whose text only its members' devices read. */
async function closed(ctx: MutationCtx, space: SpaceId, id: BlockId): Promise<Editable> {
  const found = await editable(ctx, id);
  if (found.block.space !== space || found.block.sealed === undefined)
    throw new ConvexError({ code: "NOT_SEALED", id });
  return found;
}

/** The block, which must be in `page`. */
async function sibling(ctx: MutationCtx, id: BlockId, page: PageId) {
  const block = await ctx.db.get(id);
  if (block === null || block.page !== page) throw missing(id);
  return block;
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
  const block = await sibling(ctx, parent, page);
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

/** `ids` with `id` placed after `after`, or first when `after` is null. */
function placed(ids: readonly BlockId[], id: BlockId, after: BlockId | null): BlockId[] {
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

/** The blocks whose `parent` is `id`, as the deployment holds them. */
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
 * edited or moved beneath it unseen is kept, and the write throws.
 */
async function drop(ctx: MutationCtx, block: Block): Promise<void> {
  seen(block);
  const own = await row(ctx, block.page, block._id);
  const listed = own?.blocks ?? [];
  for (const child of await children(ctx, block._id)) {
    if (!listed.includes(child._id)) throw moved(child._id);
    await drop(ctx, child);
  }
  if (own !== null) await ctx.db.delete(own._id);
  await ctx.db.delete(block._id);
}

/** The children `block` leaves to the block it merges into: those it listed and holds, then any new. */
async function orphans(ctx: MutationCtx, block: Block): Promise<BlockId[]> {
  const shown = await listed(ctx, block);
  const held = (await children(ctx, block._id)).map((child) => child._id);
  return [
    ...shown.filter((child) => held.includes(child)),
    ...held.filter((child) => !shown.includes(child)),
  ];
}

/**
 * Merges `block` into `into`: `block`'s children follow `into`'s own, in `block`'s place when it was
 * one of them, and `block` leaves its order and the page.
 */
async function absorb(ctx: MutationCtx, block: Block, into: Block): Promise<void> {
  await outside(ctx, block.page, block._id, into._id);
  const order = await home(ctx, block);
  const left = await orphans(ctx, block);
  const own = block.parent === into._id ? order : await level(ctx, block.page, into._id);
  const at = own.ids.indexOf(block._id);
  if (at >= 0) await own.write([...own.ids.slice(0, at), ...left, ...own.ids.slice(at + 1)]);
  else if (left.length > 0) await own.write([...own.ids, ...left]);
  if (block.parent !== into._id)
    await order.write(order.ids.filter((child) => child !== block._id));
  for (const child of left) await reparent(ctx, block.page, child, into._id);
  const gone = await row(ctx, block.page, block._id);
  if (gone !== null) await ctx.db.delete(gone._id);
  await ctx.db.delete(block._id);
}

/** A block row, whole, as the device holds it: a private block's `sealed` opened for its reader. */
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
  args: { id: v.id("blocks"), content: e.rich() },
  returns: v.null(),
  handler: async (ctx, { id, content }) => {
    const { block, edited } = await open(ctx, id);
    await ctx.db.patch(id, { ...written(block, content), ...edited });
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
  args: { id: v.id("blocks"), text: v.string(), base: v.optional(v.string()) },
  returns: v.null(),
  handler: async (ctx, { id, text, base }) => {
    const { block, edited } = await open(ctx, id);
    await ctx.db.patch(id, { ...written(block, typed(block.content, base, text)), ...edited });
    return null;
  },
});

/**
 * `key` set to `value` over the UTF-16 offsets `from` to `to` of `base`, the text the editor
 * showed, or cleared there on `null`: the offsets follow any change made since.
 */
export const mark = replicated.mutation({
  args: {
    id: v.id("blocks"),
    from: v.number(),
    to: v.number(),
    key: v.string(),
    value: v.any(),
    base: v.optional(v.string()),
  },
  returns: v.null(),
  handler: async (ctx, { id, from, to, key, value, base }) => {
    const { block, edited } = await open(ctx, id);
    const { text, marks } = block.content;
    const [start, end] = [from, to].map((at) => scalarAt(text, mapped(text, base, at)));
    await ctx.db.patch(id, {
      ...written(block, { text, marks: marked(marks, start ?? 0, end ?? 0, key, value) }),
      ...edited,
    });
    return null;
  },
});

/** A block's type and props: a heading's level, a to-do's `checked`, a code block's language. */
export const set = replicated.mutation({
  args: { id: v.id("blocks"), ...kindValidator },
  returns: v.null(),
  handler: async (ctx, { id, type, props }) => {
    const { edited } = await open(ctx, id);
    await ctx.db.patch(id, { type, props, ...edited });
    return null;
  },
});

/**
 * A markdown shortcut or a slash command: the block becomes `type` with `props`, and `strip`, the
 * prefix typed to ask for it (`# `, `- `, `[] `, `/heading`), leaves the start of its text.
 */
export const convert = replicated.mutation({
  args: { id: v.id("blocks"), ...kindValidator, strip: v.string() },
  returns: v.null(),
  handler: async (ctx, { id, type, props, strip }) => {
    const { block, edited } = await open(ctx, id);
    const content = stripped(block.content, strip);
    await ctx.db.patch(id, {
      type,
      props,
      ...(content === undefined ? {} : written(block, content)),
      ...edited,
    });
    return null;
  },
});

/**
 * A new block of `text` in `page` under `parent` (the body when null), after `after` (first when
 * null). Its marks are a later write: a rich text's insert seeds characters alone
 * (`docs/spec/fields/kinds.yaml, Rich`). In a private space the block's text and props are
 * `sealed`, and `text` and `props` stay empty.
 */
export const insert = replicated.mutation({
  args: {
    space: v.id("spaces"),
    page: v.id("pages"),
    parent: v.union(v.id("blocks"), v.null()),
    after: v.union(v.id("blocks"), v.null()),
    ...kindValidator,
    text: v.string(),
    sealed: v.optional(sealedBlock),
  },
  returns: v.id("blocks"),
  handler: async (ctx, { space, page, parent, after, type, props, text, sealed }) => {
    const edited = await live(ctx, space, page);
    if (
      (await kind(ctx, space)) === "private"
        ? sealed === undefined || text !== "" || Object.keys(props).length > 0
        : sealed !== undefined
    )
      throw new ConvexError({ code: "SEALED", field: "text" });
    const order = await level(ctx, page, parent ?? undefined);
    const id = await ctx.db.insert("blocks", {
      space,
      page,
      ...(parent === null ? {} : { parent }),
      type,
      props,
      content: { text, marks: [] },
      text,
      ...(sealed === undefined ? {} : { sealed }),
      seen: {},
      ...edited,
    });
    await order.write(placed(order.ids, id, after));
    return id;
  },
});

const placement = {
  space: v.id("spaces"),
  page: v.id("pages"),
  parent: v.union(v.id("blocks"), v.null()),
  after: v.union(v.id("blocks"), v.null()),
  token: v.string(),
};

/**
 * An uploaded file attached to a shared page (as `files:attach` attaches it) and placed as a
 * block under `parent` after `after`: an `image` when its type is one, else a `file`, its props as
 * BlockNote's, beside the pixel size so it never reflows.
 */
export const image = replicated.mutation({
  args: {
    ...placement,
    storageId: v.id("_storage"),
    name: v.string(),
    contentType: v.string(),
    size: v.number(),
    width: v.number(),
    height: v.number(),
  },
  returns: v.id("blocks"),
  handler: async (ctx, { parent, after, width, height, ...file }) => {
    const edited = await live(ctx, file.space, file.page);
    const order = await level(ctx, file.page, parent ?? undefined);
    const token = await attach(ctx, file);
    const id = await ctx.db.insert("blocks", {
      space: file.space,
      page: file.page,
      ...(parent === null ? {} : { parent }),
      type: file.contentType.startsWith("image/") ? "image" : "file",
      props: {
        backgroundColor: "default",
        caption: "",
        height,
        name: file.name,
        previewWidth: width,
        showPreview: true,
        textAlignment: "left",
        url: attachmentPath(token),
        width,
      },
      content: { text: "", marks: [] },
      text: "",
      seen: {},
      ...edited,
    });
    await order.write(placed(order.ids, id, after));
    return id;
  },
});

/**
 * A file posted to a local upload URL, sealed to a private space's members by this call, placed
 * as an `image` or `file` block whose `sealed` value holds its props, the image block's props
 * `image` writes, its `url` the file's path by `token`: its bytes upload only once this call
 * names them, as ciphertext (docs/spec/fields/sealed.yaml, File).
 */
export const sealedImage = replicated.mutation({
  args: {
    ...placement,
    file: sealedFile,
    type: v.union(v.literal("image"), v.literal("file")),
    sealed: sealedBlock,
  },
  returns: v.id("blocks"),
  handler: async (ctx, { space, page, parent, after, token, file, type, sealed }) => {
    const edited = await live(ctx, space, page);
    const order = await level(ctx, page, parent ?? undefined);
    const taken = await ctx.db
      .query("files")
      .withIndex("by_token", (q) => q.eq("token", token))
      .unique();
    if (taken !== null) throw new ConvexError({ code: "TOKEN_TAKEN", token });
    await ctx.db.insert("files", { space, page, token, sealed: file });
    const id = await ctx.db.insert("blocks", {
      space,
      page,
      ...(parent === null ? {} : { parent }),
      type,
      props: {},
      content: { text: "", marks: [] },
      text: "",
      sealed,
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
    id: v.id("blocks"),
    at: v.number(),
    next: v.object(kindValidator),
    base: v.optional(v.string()),
  },
  returns: v.id("blocks"),
  handler: async (ctx, { id, at, next, base }) => {
    const { block, edited } = await open(ctx, id);
    seen(block);
    const order = await home(ctx, block);
    const { head, tail } = cut(block.content, at, base);
    await ctx.db.patch(id, { ...written(block, head), ...edited });
    const created = await ctx.db.insert("blocks", {
      space: block.space,
      page: block.page,
      ...(block.parent === undefined ? {} : { parent: block.parent }),
      type: next.type,
      props: next.props,
      content: { text: tail.text, marks: [] },
      text: tail.text,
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
  args: { id: v.id("blocks"), into: v.id("blocks") },
  returns: v.null(),
  handler: async (ctx, { id, into }) => {
    const { block, edited } = await open(ctx, id);
    seen(block);
    const target = await sibling(ctx, into, block.page);
    if (into === id || target.sealed !== undefined) throw moved(id);
    await ctx.db.patch(into, {
      ...written(target, joined(target.content, block.content)),
      ...edited,
    });
    await absorb(ctx, block, target);
    return null;
  },
});

/**
 * A private block's text and props, as the device computed them from the plaintext its editor
 * shows, with its type: the head run decides between two concurrent writes, and the loser's
 * device keeps its write as a `rejected` revision.
 */
export const sealedWrite = replicated.mutation({
  args: { space: v.id("spaces"), id: v.id("blocks"), type: v.string(), sealed: sealedBlock },
  returns: v.null(),
  handler: async (ctx, { space, id, type, sealed }) => {
    const { edited } = await closed(ctx, space, id);
    await ctx.db.patch(id, { type, sealed, ...edited });
    return null;
  },
});

/** Enter in a private block: it keeps `head`, and a new sibling of `type` after it holds `tail`. */
export const sealedSplit = replicated.mutation({
  args: {
    space: v.id("spaces"),
    id: v.id("blocks"),
    type: v.string(),
    head: sealedBlock,
    tail: sealedBlock,
  },
  returns: v.id("blocks"),
  handler: async (ctx, { space, id, type, head, tail }) => {
    const { block, edited } = await closed(ctx, space, id);
    const order = await home(ctx, block);
    await ctx.db.patch(id, { sealed: head, ...edited });
    const created = await ctx.db.insert("blocks", {
      space,
      page: block.page,
      ...(block.parent === undefined ? {} : { parent: block.parent }),
      type,
      props: {},
      content: { text: "", marks: [] },
      text: "",
      sealed: tail,
      seen: {},
      ...edited,
    });
    await order.write(placed(order.ids, created, id));
    return created;
  },
});

/**
 * Backspace at a private block's start: `into` takes `sealed`, the two texts the device joined,
 * and the block's children, and the block leaves its order and the page.
 */
export const sealedMerge = replicated.mutation({
  args: {
    space: v.id("spaces"),
    id: v.id("blocks"),
    into: v.id("blocks"),
    sealed: sealedBlock,
  },
  returns: v.null(),
  handler: async (ctx, { space, id, into, sealed }) => {
    const { block, edited } = await closed(ctx, space, id);
    const { block: target } = await closed(ctx, space, into);
    if (into === id || target.page !== block.page) throw moved(id);
    await ctx.db.patch(into, { sealed, ...edited });
    await absorb(ctx, block, target);
    return null;
  },
});

/** Drag: the block, with its children, under `parent` (the body when null) after `after` (first when null). */
export const move = replicated.mutation({
  args: {
    id: v.id("blocks"),
    parent: v.union(v.id("blocks"), v.null()),
    after: v.union(v.id("blocks"), v.null()),
  },
  returns: v.null(),
  handler: async (ctx, { id, parent, after }) => {
    const { block } = await editable(ctx, id);
    await relocate(ctx, block, parent ?? undefined, after);
    return null;
  },
});

/** Tab: the block becomes the last child of the block before it; the first of its order stays (`false`). */
export const indent = replicated.mutation({
  args: { id: v.id("blocks") },
  returns: v.boolean(),
  handler: async (ctx, { id }) => {
    const { block } = await editable(ctx, id);
    const order = await home(ctx, block);
    const before = order.ids[order.ids.indexOf(id) - 1];
    if (before === undefined) return false;
    const under = await level(ctx, block.page, before);
    await relocate(ctx, block, before, under.ids.at(-1) ?? null);
    return true;
  },
});

/** Shift-Tab: the block follows its parent in its parent's order; a top-level block stays (`false`). */
export const outdent = replicated.mutation({
  args: { id: v.id("blocks") },
  returns: v.boolean(),
  handler: async (ctx, { id }) => {
    const { block } = await editable(ctx, id);
    if (block.parent === undefined) return false;
    const order = await home(ctx, block);
    await relocate(ctx, block, order.above, block.parent);
    return true;
  },
});

/** Deletes the blocks and everything beneath them, each leaving its order. */
export const remove = replicated.mutation({
  args: { ids: v.array(v.id("blocks")) },
  returns: v.null(),
  handler: async (ctx, { ids }) => {
    for (const id of ids) {
      const block = await ctx.db.get(id);
      if (block === null) continue;
      await editable(ctx, id);
      const order = await home(ctx, block);
      await order.write(order.ids.filter((child) => child !== id));
      await drop(ctx, block);
    }
    return null;
  },
});
