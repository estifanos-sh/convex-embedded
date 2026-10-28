import type { ReplicatedDataModel } from "@estifanos-sh/convex-embedded/schema";
import type { EmbeddedMutationCtx } from "@estifanos-sh/convex-embedded/server";
import type { DocumentByName } from "convex/server";
import { ConvexError, v } from "convex/values";

import { replicated } from "./_embedded/blocks";
import { attach, attachmentPath } from "./lib/attachments";
import type schema from "./schema";
import {
  clipped,
  mapped,
  marked,
  rewritten,
  scalarAt,
  scalars,
  typed,
  type Mark,
} from "../lib/rich";

type DataModel = ReplicatedDataModel<typeof schema>;
type MutationCtx = EmbeddedMutationCtx<DataModel>;
type Block = DocumentByName<DataModel, "blocks">;
type BlockId = Block["_id"];
type DocumentId = DocumentByName<DataModel, "documents">["_id"];

// Every intent an editor sends about a document's body. A block's place is its `parent` (absent
// at the top level) and its id in that parent's order, `children.blocks` or the document's
// `body.blocks`. A replay reads a collaborative order as the device read it, and a plain field and
// an index as the deployment holds them, so each write that takes a block from an order checks the
// two agree: where a concurrent writer moved the block first they part, and the write throws
// rather than leave the block in two orders or none; its device keeps it as a rejected revision.
// A write that moves a block's text to another row (`split`, `merge`) or deletes it (`remove`)
// reads the text as the device read it, so it checks `stamp` first: where another writer changed
// the text unseen, acting on what the device saw would drop that writer's text, and it throws.
// Offsets an editor sends count UTF-16 units, as its native input does; a row's marks count
// scalars. With `base`, the text the editor showed, an offset follows any change made since.

const markValidator = v.object({
  from: v.number(),
  to: v.number(),
  key: v.string(),
  value: v.any(),
});
const contentValidator = v.object({ text: v.string(), marks: v.array(markValidator) });
const kindValidator = { type: v.string(), props: v.record(v.string(), v.any()) };

/** An order a block sits in: the document's body, or a block's children. */
type Level = { ids: BlockId[]; write: (ids: BlockId[]) => Promise<void> };

function missing(id: string): ConvexError<{ code: string; id: string }> {
  return new ConvexError({ code: "NOT_FOUND", id });
}

function moved(id: string): ConvexError<{ code: string; id: string }> {
  return new ConvexError({ code: "MOVED", id });
}

/**
 * The block, once its document is one the caller may edit. The document is found by its `meta`
 * row, which exists exactly while it does: the document's own row carries its body's order, which
 * a keystroke would otherwise read whole (57 KB a keystroke at 2,000 blocks).
 */
async function editable(ctx: MutationCtx, id: BlockId): Promise<Block> {
  const block = await ctx.db.get(id);
  if (block === null) throw missing(id);
  await live(ctx, block.documentId);
  return block;
}

/** Throws unless the document exists, found by its `meta` row (see `editable`). */
async function live(ctx: MutationCtx, documentId: DocumentId): Promise<void> {
  const meta = await ctx.db
    .query("meta")
    .withIndex("by_documentId", (q) => q.eq("documentId", documentId))
    .first();
  if (meta === null) throw missing(documentId);
}

/** The block, which must be in `documentId`. */
async function sibling(ctx: MutationCtx, id: BlockId, documentId: DocumentId) {
  const block = await ctx.db.get(id);
  if (block === null || block.documentId !== documentId) throw missing(id);
  return block;
}

async function level(
  ctx: MutationCtx,
  documentId: DocumentId,
  parent: BlockId | undefined,
): Promise<Level> {
  if (parent === undefined) {
    const document = await ctx.db.get(documentId);
    if (document === null) throw missing(documentId);
    return {
      ids: [...(document.body.blocks ?? [])],
      write: (ids) => ctx.db.patch(documentId, { body: { blocks: ids } }),
    };
  }
  const row = await sibling(ctx, parent, documentId);
  return {
    ids: [...(row.children.blocks ?? [])],
    write: (ids) => ctx.db.patch(parent, { children: { ...row.children, blocks: ids } }),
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
  const found = await level(ctx, block.documentId, block.parent);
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

/** Throws when `parent` is `id` or beneath it. */
async function outside(ctx: MutationCtx, id: BlockId, parent: BlockId | undefined) {
  for (let at = parent; at !== undefined; at = (await ctx.db.get(at))?.parent) {
    if (at === id) throw new ConvexError({ code: "CYCLE", id });
  }
}

/** Throws when another writer changed the block's text since the device read it. */
function seen(block: Block): void {
  if (block.stamp !== block.children.stamp) throw moved(block._id);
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
  await outside(ctx, block._id, parent);
  const to = await level(ctx, block.documentId, parent);
  if (to.ids.includes(block._id)) throw moved(block._id);
  await from.write(from.ids.filter((id) => id !== block._id));
  await to.write(placed(to.ids, block._id, after));
  await ctx.db.patch(block._id, { parent });
}

/**
 * Deletes `block` and every block beneath it, each as the device saw it: a block another writer
 * edited or moved beneath it unseen is kept, and the write throws.
 */
async function drop(ctx: MutationCtx, block: Block): Promise<void> {
  seen(block);
  const listed = block.children.blocks ?? [];
  for (const child of await children(ctx, block._id)) {
    if (!listed.includes(child._id)) throw moved(child._id);
    await drop(ctx, child);
  }
  await ctx.db.delete(block._id);
}

/**
 * A block's rich text as the editor shows it, written whole: the engine writes what changed. The
 * marks are the editor's; a character typed beside a mark is unmarked unless they mark it
 * (`docs/spec/fields/conflicts.yaml, Marks`).
 */
export const edit = replicated.mutation({
  args: { id: v.id("blocks"), content: contentValidator },
  returns: v.null(),
  handler: async (ctx, { id, content }) => {
    const block = await editable(ctx, id);
    await ctx.db.patch(id, rewritten(block.children, content));
    return null;
  },
});

/**
 * A keystroke: the block's input changed from `base`, the text it showed, to `text`. The change
 * lands on the row where `base` still stands, so a concurrent writer's edit the input had not yet
 * shown stays, and the row's marks follow the text: typed strictly inside a mark, a character
 * takes it; typed at its edge, it is plain.
 */
export const type = replicated.mutation({
  args: { id: v.id("blocks"), text: v.string(), base: v.optional(v.string()) },
  returns: v.null(),
  handler: async (ctx, { id, text, base }) => {
    const block = await editable(ctx, id);
    await ctx.db.patch(id, rewritten(block.children, typed(block.content, base, text)));
    return null;
  },
});

/**
 * Sets `key` to `value` over the UTF-16 range `from` to `to` of the text the editor showed
 * (`base`), or clears it on `null`.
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
    const block = await editable(ctx, id);
    const { text, marks } = block.content;
    const [start, end] = [from, to].map((at) => scalarAt(text, mapped(text, base, at)));
    await ctx.db.patch(
      id,
      rewritten(block.children, { text, marks: marked(marks, start ?? 0, end ?? 0, key, value) }),
    );
    return null;
  },
});

/** A block's type and props: a heading's level, a to-do's `checked`, a code block's language. */
export const set = replicated.mutation({
  args: { id: v.id("blocks"), ...kindValidator },
  returns: v.null(),
  handler: async (ctx, { id, type, props }) => {
    await editable(ctx, id);
    await ctx.db.patch(id, { type, props });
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
    const block = await editable(ctx, id);
    const { text } = block.content;
    await ctx.db.patch(id, {
      type,
      props,
      ...(strip !== "" && text.startsWith(strip)
        ? rewritten(block.children, typed(block.content, text, text.slice(strip.length)))
        : {}),
    });
    return null;
  },
});

/**
 * A new block of `text` under `parent` (the body when null), after `after` (first when null). Its
 * marks are a later write: a rich text's insert seeds characters alone
 * (`docs/spec/fields/kinds.yaml, Rich`).
 */
export const insert = replicated.mutation({
  args: {
    documentId: v.id("documents"),
    parent: v.union(v.id("blocks"), v.null()),
    after: v.union(v.id("blocks"), v.null()),
    ...kindValidator,
    text: v.string(),
  },
  returns: v.id("blocks"),
  handler: async (ctx, { documentId, parent, after, type, props, text }) => {
    await live(ctx, documentId);
    const order = await level(ctx, documentId, parent ?? undefined);
    const id = await ctx.db.insert("blocks", {
      documentId,
      ...(parent === null ? {} : { parent }),
      type,
      props,
      content: { text, marks: [] },
      children: {},
    });
    await order.write(placed(order.ids, id, after));
    return id;
  },
});

/**
 * An uploaded file attached to the document (as `files:attach` attaches it) and placed as a block
 * under `parent` (the body when null) after `after` (first when null): an `image` when its type is
 * one, else a `file`, its props as BlockNote's, beside the pixel size so it never reflows.
 */
export const image = replicated.mutation({
  args: {
    documentId: v.id("documents"),
    parent: v.union(v.id("blocks"), v.null()),
    after: v.union(v.id("blocks"), v.null()),
    storageId: v.id("_storage"),
    token: v.string(),
    name: v.string(),
    contentType: v.string(),
    size: v.number(),
    width: v.number(),
    height: v.number(),
  },
  returns: v.id("blocks"),
  handler: async (ctx, { parent, after, width, height, ...file }) => {
    await live(ctx, file.documentId);
    const order = await level(ctx, file.documentId, parent ?? undefined);
    const token = await attach(ctx, file);
    const id = await ctx.db.insert("blocks", {
      documentId: file.documentId,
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
      children: {},
    });
    await order.write(placed(order.ids, id, after));
    return id;
  },
});

/**
 * Enter at the UTF-16 offset `at` of the text the editor showed (`base`): the block keeps its text
 * before it and its children; a new
 * sibling after it, of `next`'s type, holds the rest as plain text. The rest's marks are the
 * client's following `edit` of the new block, since an insert carries no marks.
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
    const block = await editable(ctx, id);
    seen(block);
    const order = await home(ctx, block);
    const { text, marks } = block.content;
    const cut = scalarAt(text, mapped(text, base, at));
    const all = Array.from(text);
    const head = all.slice(0, cut).join("");
    await ctx.db.patch(
      id,
      rewritten(block.children, { text: head, marks: clipped(marks, 0, cut) }),
    );
    const created = await ctx.db.insert("blocks", {
      documentId: block.documentId,
      ...(block.parent === undefined ? {} : { parent: block.parent }),
      type: next.type,
      props: next.props,
      content: { text: all.slice(cut).join(""), marks: [] },
      children: {},
    });
    await order.write(placed(order.ids, created, id));
    return created;
  },
});

/**
 * Backspace at a block's start: its text and marks join the end of `into`'s, its children follow
 * `into`'s (in its place when it was one of them), and it leaves its order and the document.
 */
export const merge = replicated.mutation({
  args: { id: v.id("blocks"), into: v.id("blocks") },
  returns: v.null(),
  handler: async (ctx, { id, into }) => {
    const block = await editable(ctx, id);
    seen(block);
    const target = await sibling(ctx, into, block.documentId);
    if (into === id) throw moved(id);
    await outside(ctx, id, into);
    const order = await home(ctx, block);
    const listed = block.children.blocks ?? [];
    const held = (await children(ctx, id)).map((child) => child._id);
    const adopted = [
      ...listed.filter((child) => held.includes(child)),
      ...held.filter((child) => !listed.includes(child)),
    ];
    const offset = scalars(target.content.text);
    const content = {
      text: target.content.text + block.content.text,
      marks: [
        ...target.content.marks,
        ...block.content.marks.map((mark: Mark) => ({
          ...mark,
          from: mark.from + offset,
          to: mark.to + offset,
        })),
      ],
    };
    const own = target.children.blocks ?? [];
    if (block.parent === into) {
      const at = own.indexOf(id);
      await ctx.db.patch(
        into,
        rewritten(target.children, content, [
          ...own.slice(0, at),
          ...adopted,
          ...own.slice(at + 1),
        ]),
      );
    } else {
      await ctx.db.patch(
        into,
        rewritten(
          target.children,
          content,
          adopted.length === 0 ? target.children.blocks : [...own, ...adopted],
        ),
      );
      await order.write(order.ids.filter((child) => child !== id));
    }
    for (const child of adopted) await ctx.db.patch(child, { parent: into });
    await ctx.db.delete(id);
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
    const block = await editable(ctx, id);
    if (parent !== null) await sibling(ctx, parent, block.documentId);
    await relocate(ctx, block, parent ?? undefined, after);
    return null;
  },
});

/** Tab: the block becomes the last child of the block before it; the first of its order stays (`false`). */
export const indent = replicated.mutation({
  args: { id: v.id("blocks") },
  returns: v.boolean(),
  handler: async (ctx, { id }) => {
    const block = await editable(ctx, id);
    const order = await home(ctx, block);
    const before = order.ids[order.ids.indexOf(id) - 1];
    if (before === undefined) return false;
    const parent = await sibling(ctx, before, block.documentId);
    await relocate(ctx, block, before, parent.children.blocks?.at(-1) ?? null);
    return true;
  },
});

/** Shift-Tab: the block follows its parent in its parent's order; a top-level block stays (`false`). */
export const outdent = replicated.mutation({
  args: { id: v.id("blocks") },
  returns: v.boolean(),
  handler: async (ctx, { id }) => {
    const block = await editable(ctx, id);
    if (block.parent === undefined) return false;
    const parent = await sibling(ctx, block.parent, block.documentId);
    await relocate(ctx, block, parent.parent, parent._id);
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

export const experimental_reuseContext = true;
