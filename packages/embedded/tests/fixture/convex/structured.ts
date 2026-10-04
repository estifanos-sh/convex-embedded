import type { EmbeddedMutationCtx, Replicated } from "@estifanos-sh/convex-embedded/server";
import type { DocumentByName } from "convex/server";
import { ConvexError, v } from "convex/values";
import type { Id } from "./_generated/dataModel";

import { replicated } from "./embedded";

/**
 * A structured document as Convex normalizes one (AGENTS.md, "Fields"): its blocks are rows with
 * their own rich text, the document's `body.blocks` and each block's `children.blocks` hold the
 * order beneath them as lists of ids, and every write is a plain `insert`, `patch` or `delete`.
 * A block's parent is a plain prop beside the editor's own key. A comment is a row naming a block
 * by its typed id: the demo's schema has no comments table, so it is a `savedBlocks` row, whose
 * `block` is the one `v.id("blocks")` a row outside the order holds, under a `comment:` revId.
 */

type Mark = Block["content"]["marks"][number];
type Order = Id<"blocks">[];

type Model = typeof replicated extends Replicated<infer M> ? M : never;
type Block = DocumentByName<Model, "blocks">;

const COMMENT = "comment:";

/** `order` with `id` placed after `after`: first when `after` is null, last when it is gone. */
function placed(order: readonly Id<"blocks">[], id: Id<"blocks">, after: Id<"blocks"> | null) {
  const without = order.filter((held) => held !== id);
  const found = after === null ? -1 : without.indexOf(after);
  const at = after === null ? 0 : found === -1 ? without.length : found + 1;
  return [...without.slice(0, at), id, ...without.slice(at)];
}

class Body {
  constructor(
    readonly ctx: EmbeddedMutationCtx<Model>,
    readonly document: Id<"documents">,
  ) {}

  async block(id: Id<"blocks">): Promise<Block> {
    const block = await this.ctx.db.get(id);
    if (block === null || block.documentId !== this.document) throw new ConvexError("missing");
    return block;
  }

  parent(block: Block): Id<"blocks"> | null {
    const parent = block.props["parent"];
    return typeof parent === "string" ? (parent as Id<"blocks">) : null;
  }

  async order(parent: Id<"blocks"> | null): Promise<Order> {
    if (parent === null) {
      const document = await this.ctx.db.get(this.document);
      if (document === null) throw new ConvexError("missing");
      return document.body.blocks ?? [];
    }
    return (await this.block(parent)).children.blocks ?? [];
  }

  async write(parent: Id<"blocks"> | null, order: Order): Promise<void> {
    if (parent === null) await this.ctx.db.patch(this.document, { body: { blocks: order } });
    else await this.ctx.db.patch(parent, { children: { blocks: order } });
  }

  async place(id: Id<"blocks">, parent: Id<"blocks"> | null, after: Id<"blocks"> | null) {
    await this.write(parent, placed(await this.order(parent), id, after));
  }

  async unplace(id: Id<"blocks">, parent: Id<"blocks"> | null) {
    const order = await this.order(parent);
    if (order.includes(id))
      await this.write(
        parent,
        order.filter((held) => held !== id),
      );
  }

  /** Whether `ancestor` is `block` or above it, by the parents the rows hold. */
  async above(ancestor: Id<"blocks">, block: Id<"blocks"> | null): Promise<boolean> {
    let cursor = block;
    for (let steps = 0; cursor !== null && steps < 256; steps += 1) {
      if (cursor === ancestor) return true;
      cursor = this.parent(await this.block(cursor));
    }
    return false;
  }

  async insert(key: string, text: string, parent: Id<"blocks"> | null) {
    return await this.ctx.db.insert("blocks", {
      documentId: this.document,
      type: "paragraph",
      props: parent === null ? { key } : { key, parent },
      content: { text, marks: [] },
      children: {},
    });
  }

  /** Delete `id` and every block below it. */
  async remove(id: Id<"blocks">): Promise<void> {
    const block = await this.block(id);
    for (const child of block.children.blocks ?? []) {
      const held = await this.ctx.db.get(child);
      if (held !== null) await this.remove(child);
    }
    await this.ctx.db.delete(id);
  }
}

function clamp(index: number, text: string) {
  return Math.max(0, Math.min(index, Array.from(text).length));
}

const parentArg = v.union(v.id("blocks"), v.null());

export const create = replicated.mutation({
  args: { slug: v.string() },
  returns: v.id("documents"),
  handler: async (ctx, { slug }) =>
    await ctx.db.insert("documents", { body: {}, slug, title: "", updatedAt: 0 }),
});

export const add = replicated.mutation({
  args: {
    document: v.id("documents"),
    parent: parentArg,
    after: v.union(v.id("blocks"), v.null()),
    key: v.string(),
    text: v.string(),
  },
  returns: v.id("blocks"),
  handler: async (ctx, { document, parent, after, key, text }) => {
    const body = new Body(ctx, document);
    if (parent !== null) await body.block(parent);
    const id = await body.insert(key, text, parent);
    await body.place(id, parent, after);
    return id;
  },
});

export const move = replicated.mutation({
  args: {
    document: v.id("documents"),
    block: v.id("blocks"),
    parent: parentArg,
    after: v.union(v.id("blocks"), v.null()),
  },
  returns: v.null(),
  handler: async (ctx, { document, block, parent, after }) => {
    const body = new Body(ctx, document);
    const row = await body.block(block);
    if (parent !== null && (await body.above(block, parent))) throw new ConvexError("cycle");
    await body.unplace(block, body.parent(row));
    await body.place(block, parent, after);
    const { parent: _, ...props } = row.props;
    await ctx.db.patch(block, { props: parent === null ? props : { ...props, parent } });
    return null;
  },
});

export const type = replicated.mutation({
  args: { document: v.id("documents"), block: v.id("blocks"), index: v.number(), text: v.string() },
  returns: v.null(),
  handler: async (ctx, { document, block, index, text }) => {
    const row = await new Body(ctx, document).block(block);
    const scalars = Array.from(row.content.text);
    const at = clamp(index, row.content.text);
    const length = Array.from(text).length;
    scalars.splice(at, 0, ...Array.from(text));
    const marks = row.content.marks.map((mark: Mark) => ({
      ...mark,
      from: mark.from >= at ? mark.from + length : mark.from,
      to: mark.to > at ? mark.to + length : mark.to,
    }));
    await ctx.db.patch(block, { content: { text: scalars.join(""), marks } });
    return null;
  },
});

export const mark = replicated.mutation({
  args: {
    document: v.id("documents"),
    block: v.id("blocks"),
    from: v.number(),
    to: v.number(),
    key: v.string(),
  },
  returns: v.null(),
  handler: async (ctx, { document, block, from, to, key }) => {
    const row = await new Body(ctx, document).block(block);
    const [start, end] = [clamp(from, row.content.text), clamp(to, row.content.text)];
    if (start >= end) return null;
    const marks = [...row.content.marks, { from: start, to: end, key, value: true }];
    await ctx.db.patch(block, { content: { text: row.content.text, marks } });
    return null;
  },
});

export const split = replicated.mutation({
  args: { document: v.id("documents"), block: v.id("blocks"), at: v.number(), key: v.string() },
  returns: v.id("blocks"),
  handler: async (ctx, { document, block, at, key }) => {
    const body = new Body(ctx, document);
    const row = await body.block(block);
    const scalars = Array.from(row.content.text);
    const cut = clamp(at, row.content.text);
    const marks = row.content.marks
      .filter((mark: Mark) => mark.from < cut)
      .map((mark: Mark) => ({ ...mark, to: Math.min(mark.to, cut) }));
    await ctx.db.patch(block, { content: { text: scalars.slice(0, cut).join(""), marks } });
    const parent = body.parent(row);
    const id = await body.insert(key, scalars.slice(cut).join(""), parent);
    await body.place(id, parent, block);
    return id;
  },
});

export const merge = replicated.mutation({
  args: { document: v.id("documents"), block: v.id("blocks"), next: v.id("blocks") },
  returns: v.null(),
  handler: async (ctx, { document, block, next }) => {
    const body = new Body(ctx, document);
    const [row, following] = [await body.block(block), await body.block(next)];
    if (block === next || (await body.above(next, block))) throw new ConvexError("cycle");
    const length = Array.from(row.content.text).length;
    const marks = [
      ...row.content.marks,
      ...following.content.marks.map((mark: Mark) => ({
        ...mark,
        from: mark.from + length,
        to: mark.to + length,
      })),
    ];
    const children = [...(row.children.blocks ?? []), ...(following.children.blocks ?? [])];
    await ctx.db.patch(block, {
      content: { text: row.content.text + following.content.text, marks },
      children: { blocks: children },
    });
    for (const child of following.children.blocks ?? []) {
      const held = await ctx.db.get(child);
      if (held !== null) await ctx.db.patch(child, { props: { ...held.props, parent: block } });
    }
    await body.unplace(next, body.parent(following));
    await ctx.db.delete(next);
    return null;
  },
});

export const remove = replicated.mutation({
  args: { document: v.id("documents"), block: v.id("blocks") },
  returns: v.null(),
  handler: async (ctx, { document, block }) => {
    const body = new Body(ctx, document);
    const row = await body.block(block);
    await body.unplace(block, body.parent(row));
    await body.remove(block);
    return null;
  },
});

export const retitle = replicated.mutation({
  args: { document: v.id("documents"), index: v.number(), text: v.string() },
  returns: v.null(),
  handler: async (ctx, { document, index, text }) => {
    const row = await ctx.db.get(document);
    if (row === null) throw new ConvexError("missing");
    const scalars = Array.from(row.title);
    scalars.splice(clamp(index, row.title), 0, ...Array.from(text));
    await ctx.db.patch(document, { title: scalars.join("") });
    return null;
  },
});

export const comment = replicated.mutation({
  args: { document: v.id("documents"), block: v.id("blocks"), key: v.string() },
  returns: v.null(),
  handler: async (ctx, { document, block, key }) => {
    await new Body(ctx, document).block(block);
    await ctx.db.insert("savedBlocks", {
      block,
      documentId: document,
      revId: `${COMMENT}${key}`,
      type: "comment",
      props: {},
      children: {},
      content: { text: key },
    });
    return null;
  },
});

type Node = {
  id: string;
  key: unknown;
  text: string;
  marks: Mark[];
  children: Node[];
};

/**
 * The whole document as one replica holds it: its title, its block tree walked from the
 * document's order (an id whose row is gone reads as `null`), the blocks no order reaches, and
 * every comment with the key of the block it names, `null` once that block is deleted.
 */
export const snapshot = replicated.query({
  args: { document: v.id("documents") },
  returns: v.any(),
  handler: async (ctx, { document }) => {
    const row = await ctx.db.get(document);
    if (row === null) return null;
    const seen = new Set<string>();
    const walk = async (order: readonly Id<"blocks">[], depth: number): Promise<(Node | null)[]> =>
      await Promise.all(
        order.map(async (id) => {
          const block = await ctx.db.get(id);
          if (block === null || depth > 64) return null;
          seen.add(block._id);
          return {
            id: block._id,
            key: block.props["key"],
            text: block.content.text,
            marks: block.content.marks,
            children: (await walk(block.children.blocks ?? [], depth + 1)).filter(
              (child): child is Node => child !== null,
            ),
          };
        }),
      );
    const tree = await walk(row.body.blocks ?? [], 0);
    const blocks = await ctx.db
      .query("blocks")
      .withIndex("by_documentId", (q) => q.eq("documentId", document))
      .take(512);
    const loose = blocks
      .filter((block) => !seen.has(block._id))
      .map((block) => String(block.props["key"]))
      .sort();
    const comments = await ctx.db
      .query("savedBlocks")
      .withIndex("by_revId", (q) => q.gte("revId", COMMENT).lt("revId", `${COMMENT}￿`))
      .take(512);
    const named = await Promise.all(
      comments
        .filter((held) => held.documentId === document)
        .map(async (held) => ({
          key: held.revId.slice(COMMENT.length),
          block: (await ctx.db.get(held.block))?.props["key"] ?? null,
        })),
    );
    return {
      title: row.title,
      tree,
      loose,
      comments: named.sort((left, right) => left.key.localeCompare(right.key)),
    };
  },
});
