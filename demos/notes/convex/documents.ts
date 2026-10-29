import {
  paginationOptsValidator,
  paginationResultValidator,
  type PaginationOptions,
} from "convex/server";
import { type GenericId, type Infer, type Validator, type Value, v } from "convex/values";

import { replicated } from "./_embedded/documents";
import { read as readTime } from "./time";
import { rewritten, typed } from "../lib/rich";
import { rebase } from "../lib/title";

const summaryValidator = v.object({
  _creationTime: v.number(),
  _id: v.id("documents"),
  slug: v.string(),
  title: v.string(),
  updatedAt: v.number(),
});

export type DocumentSummary = Infer<typeof summaryValidator>;

const textSpliceValidator = v.object({
  delete: v.number(),
  index: v.number(),
  insert: v.string(),
});

/** The most documents a page of a list holds; a larger ask reads this many and continues. */
const MAX_DOCUMENTS = 64;

function requireCanEdit<Document extends { _id: GenericId<"documents"> }>(
  document: Document | null,
): asserts document is Document {
  if (!document) throw new Error("Document not found.");
}

/**
 * Document metadata without the document body. `title` is a merge string: it backs the search
 * index, which searches its rendered text, and no database index.
 * `slug` is an opaque indexed selector for remote replication tests; the demos use the merge title
 * as the document's visible name.
 */
export const read = replicated.query({
  args: {
    id: v.id("documents").optional(),
    slug: v.string().optional(),
    limit: v.number().optional(),
    prefix: v.string().optional(),
  },
  returns: v.array(summaryValidator),
  handler: async (ctx, args) => {
    if (args.id !== undefined) {
      const document = await ctx.db.get(args.id);
      return document ? [summary(document)] : [];
    }
    if (args.slug !== undefined) {
      const slug = args.slug;
      const document = await ctx.db
        .query("documents")
        .withIndex("by_slug", (q) => q.eq("slug", slug))
        .unique();
      return document ? [summary(document)] : [];
    }
    const limit = documentLimit(args.limit);
    if (args.prefix !== undefined) {
      const prefix = args.prefix;
      const rows = await ctx.db
        .query("documents")
        .withIndex("by_slug", (q) => q.gte("slug", prefix).lt("slug", `${prefix}\uffff`))
        .take(limit);
      return rows.map(summary);
    }
    const rows = await ctx.db
      .query("documents")
      .withIndex("by_updatedAt")
      .order("desc")
      .take(limit);
    return rows.map(summary);
  },
});

/** Every document, most recently updated first, a page at a time. */
export const list = replicated.query({
  args: { paginationOpts: paginationOptsValidator },
  returns: paginationResultValidator(summaryValidator),
  handler: async (ctx, args) => {
    const result = await ctx.db
      .query("documents")
      .withIndex("by_updatedAt")
      .order("desc")
      .paginate(pageOptions(args.paginationOpts));
    return { ...result, page: result.page.map(summary) };
  },
});

/** The documents whose collaborative title matches `query`, most relevant first, a page at a time. */
export const search = replicated.query({
  args: { query: v.string(), paginationOpts: paginationOptsValidator },
  returns: paginationResultValidator(summaryValidator),
  handler: async (ctx, args) => {
    const result = await ctx.db
      .query("documents")
      .withSearchIndex("search_title", (q) => q.search("title", args.query))
      .paginate(pageOptions(args.paginationOpts));
    return { ...result, page: result.page.map(summary) };
  },
});

function pageOptions(options: PaginationOptions): PaginationOptions {
  return { ...options, numItems: Math.min(options.numItems, MAX_DOCUMENTS) };
}

function summary(document: {
  _creationTime: number;
  _id: GenericId<"documents">;
  slug: string;
  title: string;
  updatedAt: number;
}) {
  return {
    _creationTime: document._creationTime,
    _id: document._id,
    slug: document.slug,
    title: document.title,
    updatedAt: document.updatedAt,
  };
}

function documentLimit(value: number | undefined): number {
  if (value === undefined) return 40;
  if (!Number.isFinite(value)) throw new Error("limit must be a finite number.");
  return Math.min(MAX_DOCUMENTS, Math.max(1, Math.trunc(value)));
}

/**
 * Persist a document's metadata. Without `id`, inserts a new document whose `title` seeds the merge
 * string and whose `body` starts as an empty document. With `id`, the arguments must carry
 * exactly one write intent: `splices` against the collaborative `title`, a `slug` change, or an
 * `updatedAt` patch. Combining intents throws rather than silently dropping the extra fields, and
 * an `id` that names no intent throws too. `title` is create-only once a document exists — an
 * existing title changes through `splices` here or through {@link editTitle} — and `body` never
 * travels here at all; it moves through {@link saveBody}.
 */
export const write = replicated.mutation({
  args: {
    id: v.id("documents").optional(),
    slug: v.string().optional(),
    title: v.string().optional(),
    updatedAt: v.number().optional(),
    splices: v.array(textSpliceValidator).optional(),
  },
  returns: summaryValidator,
  handler: async (ctx, args) => {
    if (args.id === undefined) {
      const id = await ctx.db.insert("documents", {
        body: {},
        slug: args.slug ?? "untitled",
        title: args.title ?? "Untitled",
        updatedAt: args.updatedAt ?? readTime(),
      });
      await ctx.db.insert("meta", { documentId: id, likes: 0, tags: [] });
      const created = await ctx.db.get(id);
      if (!created) throw new Error("Document was not created.");
      return summary(created);
    }
    const existing = await ctx.db.get(args.id);
    if (!existing) throw new Error("Document not found.");
    if (args.title !== undefined) {
      throw new Error("An existing title changes through splices; title is create-only.");
    }
    if (args.slug !== undefined && (args.splices !== undefined || args.updatedAt !== undefined)) {
      throw new Error("A slug change must be the only edit; do not combine slug with splices.");
    }
    if (args.splices !== undefined && args.updatedAt !== undefined) {
      throw new Error(
        "A title edit and an updatedAt patch are separate edits; do not send updatedAt with splices.",
      );
    }
    if (args.splices !== undefined) {
      await ctx.db.patch(args.id, {
        title: spliced(existing.title, args.splices),
        updatedAt: readTime(),
      });
    } else if (args.slug !== undefined) {
      await ctx.db.patch(args.id, { slug: args.slug });
    } else if (args.updatedAt !== undefined) {
      await ctx.db.patch(args.id, { updatedAt: args.updatedAt });
    } else {
      throw new Error("An update requires splices, slug, or updatedAt.");
    }
    const updated = await ctx.db.get(args.id);
    if (!updated) throw new Error("Document not found.");
    return summary(updated);
  },
});

/**
 * One edit of the title: the change from `base`, the text the editor showed, to `next`, rebased
 * onto the title as it stands and written back; the engine merges the write with every concurrent
 * one.
 */
export const editTitle = replicated.mutation({
  args: { id: v.id("documents"), base: v.optional(v.string()), next: v.string() },
  returns: v.null(),
  handler: async (ctx, args) => {
    const document = await ctx.db.get(args.id);
    requireCanEdit(document);
    await ctx.db.patch(args.id, { title: rebase(document.title, args.base, args.next) });
    return null;
  },
});

const markValidator = v.object({
  from: v.number(),
  to: v.number(),
  key: v.string(),
  value: v.any(),
});

const blockValidator = v.object({
  _id: v.id("blocks"),
  _creationTime: v.number(),
  children: v.object({
    blocks: v.optional(v.array(v.id("blocks"))),
    stamp: v.optional(v.number()),
  }),
  content: v.object({ text: v.string(), marks: v.array(markValidator) }),
  documentId: v.id("documents"),
  parent: v.optional(v.id("blocks")),
  props: v.record(v.string(), v.any()),
  stamp: v.optional(v.number()),
  table: v.optional(v.any()),
  type: v.string(),
});

/**
 * A block as the editor writes it: its row's id when it has one, and the editor's own key;
 * for a row, `base` is the block as the editor last read it, so only what the editor changed is
 * written and a concurrent writer's change to anything else stays. `within` is the key of the
 * block it is a child of, so a body of any depth travels as one list, in the order it shows.
 */
export type BlockWrite = {
  id?: string;
  key: string;
  within?: string;
  base?: { content: boolean; text?: string; children: string[] };
  type: string;
  props: Record<string, unknown>;
  content: { text: string; marks: { from: number; to: number; key: string; value: Value }[] };
  table?: unknown;
};

/** A block the editor left as its row holds it: only its place is written. */
export type BlockKept = { id: string; within?: string };

const blockKeptValidator: Validator<BlockKept, "required", string> = v.object({
  id: v.id("blocks"),
  within: v.optional(v.string()),
});

const blockWriteValidator: Validator<BlockWrite, "required", string> = v.object({
  id: v.optional(v.id("blocks")),
  key: v.string(),
  within: v.optional(v.string()),
  base: v.optional(
    v.object({
      content: v.boolean(),
      text: v.optional(v.string()),
      children: v.array(v.id("blocks")),
    }),
  ),
  type: v.string(),
  props: v.record(v.string(), v.any()),
  content: v.object({ text: v.string(), marks: v.array(markValidator) }),
  table: v.optional(v.any()),
});

const blockSavedValidator = v.union(blockKeptValidator, blockWriteValidator);

/** The order of a document's top-level blocks. */
export const outline = replicated.query({
  args: { id: v.id("documents") },
  returns: v.array(v.id("blocks")),
  handler: async (ctx, args) => {
    const document = await ctx.db.get(args.id);
    requireCanEdit(document);
    return document.body.blocks ?? [];
  },
});

/** A document's blocks, a page at a time: each its type, props, rich text and child order. */
export const blocks = replicated.query({
  args: { id: v.id("documents"), paginationOpts: paginationOptsValidator },
  returns: paginationResultValidator(blockValidator),
  handler: async (ctx, args) =>
    await ctx.db
      .query("blocks")
      .withIndex("by_documentId", (q) => q.eq("documentId", args.id))
      .paginate(args.paginationOpts),
});

/**
 * The id a block is filed under now, null once it is gone: a block this device inserted answers
 * its minted id until the insert settles, then its hosted id (`docs/spec/storage/ids.md, Settled`),
 * so an editor follows the block it made across the refile.
 */
export const block = replicated.query({
  args: { id: v.id("blocks") },
  returns: v.union(v.id("blocks"), v.null()),
  handler: async (ctx, args) => (await ctx.db.get(args.id))?._id ?? null,
});

type Content = BlockWrite["content"];

/** The text `next` adds to `base`: all of `next` when there is no base. */
function typedSince(base: string | undefined, next: string): string {
  if (base === undefined) return next;
  const was = Array.from(base);
  const now = Array.from(next);
  let prefix = 0;
  while (prefix < was.length && prefix < now.length && was[prefix] === now[prefix]) prefix++;
  let suffix = 0;
  while (
    suffix + prefix < was.length &&
    suffix + prefix < now.length &&
    was[was.length - suffix - 1] === now[now.length - suffix - 1]
  )
    suffix++;
  return now.slice(prefix, now.length - suffix).join("");
}

/**
 * The content a write leaves: the editor's own edit since `base`, the text it last showed, laid
 * onto what the row holds now. A whole value written from a view older than the row would put
 * back what another writer removed; with no base, or with the row as the editor last showed it,
 * the editor's content stands.
 */
function rebasedContent(current: Content, base: string | undefined, next: Content): Content {
  if (base === undefined || base === current.text) return next;
  return typed(current, base, next.text);
}

/**
 * Writes the editor's blocks: each block the editor changed is patched to what it shows, each
 * new one inserted as a row, each the editor removed deleted, and every order the editor changed
 * written as the list of ids it shows; a block it left alone travels as its id alone, its place.
 * A new block's marks and children land with the next write, since a row's collaborative fields
 * are written by a later mutation than the one that inserts it. Returns each new block's row id,
 * by the id the editor gave it.
 */
export const saveBody = replicated.mutation({
  args: {
    id: v.id("documents"),
    blocks: v.array(blockSavedValidator),
    base: v.array(v.id("blocks")),
    removed: v.array(v.id("blocks")),
  },
  returns: v.record(v.string(), v.id("blocks")),
  handler: async (ctx, args) => {
    const document = await ctx.db.get(args.id);
    requireCanEdit(document);
    const created: Record<string, GenericId<"blocks">> = {};
    const children = new Map<string | undefined, (BlockWrite | BlockKept)[]>();
    for (const block of args.blocks) {
      const siblings = children.get(block.within);
      if (siblings === undefined) children.set(block.within, [block]);
      else siblings.push(block);
    }
    const keys = new Set<string>();
    for (const block of args.blocks) {
      if (!("key" in block)) continue;
      if (keys.has(block.key)) throw new Error(`Block key ${block.key} is saved twice.`);
      keys.add(block.key);
    }
    let reachedCount = 0;
    for (const frontier = [undefined as string | undefined]; frontier.length > 0;) {
      const at = frontier.pop();
      for (const block of children.get(at) ?? []) {
        reachedCount += 1;
        if (!("key" in block)) continue;
        frontier.push(block.key);
        if (children.has(block.key)) {
          const known = ctx.db.normalizeId("blocks", block.id ?? "");
          const row = known === null ? null : await ctx.db.get(known);
          if (row === null || row.documentId !== args.id)
            throw new Error(`Block ${block.key} is new and cannot hold children yet.`);
        }
      }
    }
    if (reachedCount !== args.blocks.length)
      throw new Error("A saved block is within a block that is not in the list, or within itself.");
    const write = async (
      blocks: readonly (BlockWrite | BlockKept)[],
      parent: GenericId<"blocks"> | undefined,
    ): Promise<Written> => {
      const written: Written = { ids: [], kept: new Set() };
      for (const block of blocks) {
        const known = ctx.db.normalizeId("blocks", block.id ?? "");
        if (!("key" in block)) {
          if (known === null) continue;
          written.ids.push(known);
          written.kept.add(known);
          continue;
        }
        const existing = known === null ? null : await ctx.db.get(known);
        if (existing === null || existing.documentId !== args.id) {
          const id = await ctx.db.insert("blocks", {
            documentId: args.id,
            ...(parent === undefined ? {} : { parent }),
            type: block.type,
            props: block.props,
            ...(block.table === undefined ? {} : { table: block.table }),
            // A row another writer removed under the editor comes back holding only what the
            // editor typed since it last showed the row, never the text that writer removed.
            content: { text: typedSince(block.base?.text, block.content.text), marks: [] },
            children: {},
          });
          created[block.key] = id;
          written.ids.push(id);
          continue;
        }
        const order = await reorder(
          () => existing.children.blocks ?? [],
          block.base?.children,
          await write(children.get(block.key) ?? [], existing._id),
          existing._id,
        );
        const text =
          block.base?.content === false
            ? undefined
            : rewritten(
                existing.children,
                rebasedContent(existing.content, block.base?.text, block.content),
                order,
              );
        const patch = {
          ...(existing.parent === parent ? {} : { parent }),
          ...(text === undefined
            ? order === undefined
              ? {}
              : { children: { ...existing.children, blocks: order } }
            : { ...text, type: block.type, props: block.props, table: block.table }),
        };
        if (Object.keys(patch).length > 0) await ctx.db.patch(existing._id, patch);
        written.ids.push(existing._id);
      }
      return written;
    };
    /**
     * The order the editor changed, laid over the row's. A kept block another writer removed or
     * moved to another list stays out of this one, and so does one of another document.
     * `undefined` when the editor changed nothing.
     */
    const reorder = async (
      current: () => readonly GenericId<"blocks">[],
      base: readonly string[] | undefined,
      next: Written,
      parent: GenericId<"blocks"> | undefined,
    ): Promise<GenericId<"blocks">[] | undefined> => {
      // A handler discloses what it reads and the push reads ahead the base of every field a record
      // reads, so an order the editor left alone is not read (docs/spec/principles.yaml, Cost).
      if (same(base ?? [], next.ids)) return undefined;
      const held = current();
      const now = new Set<string>(held);
      const read = new Set<string>(base ?? []);
      const present: GenericId<"blocks">[] = [];
      for (const id of next.ids) {
        if (next.kept.has(id)) {
          if (read.has(id) && !now.has(id)) continue;
          const kept = await ctx.db.get(id);
          if (kept?.documentId !== args.id) continue;
          if (kept.parent !== parent) await ctx.db.patch(id, { parent });
        }
        present.push(id);
      }
      return rebased(() => held, base, present);
    };
    const order = await reorder(
      () => document.body.blocks ?? [],
      args.base,
      await write(children.get(undefined) ?? [], undefined),
      undefined,
    );
    // A body edit leaves the document's plain fields alone, as an edit of the body's text does.
    if (order !== undefined) await ctx.db.patch(args.id, { body: { blocks: order } });
    for (const removed of args.removed) {
      const block = await ctx.db.get(removed);
      if (block?.documentId === args.id) await ctx.db.delete(removed);
    }
    return created;
  },
});

/** The ids a level of a save names, in order, and those of blocks it kept as they were. */
type Written = { ids: GenericId<"blocks">[]; kept: Set<GenericId<"blocks">> };

function same(left: readonly string[], right: readonly string[]): boolean {
  return left.length === right.length && left.every((id, at) => right[at] === id);
}

export const del = replicated.mutation({
  args: { id: v.id("documents") },
  returns: v.null(),
  handler: async (ctx, args) => {
    const attachments = await ctx.db
      .query("attachments")
      .withIndex("by_documentId", (q) => q.eq("documentId", args.id))
      .take(512);
    if (attachments.length === 512) {
      throw new Error("Delete attachments before deleting this document.");
    }
    for (const attachment of attachments) {
      await ctx.db.delete(attachment._id);
    }
    const meta = await ctx.db
      .query("meta")
      .withIndex("by_documentId", (q) => q.eq("documentId", args.id))
      .collect();
    for (const row of meta) await ctx.db.delete(row._id);
    await ctx.db.delete(args.id);
    return null;
  },
});

/**
 * An order the editor changed from `base` to `next`, laid over the order the row holds now: what
 * the editor removed goes, what it added or moved lands after the block before it in `next`, and
 * a block another writer added stays.
 */
function rebased<Id extends string>(
  current: () => readonly Id[],
  base: readonly string[] | undefined,
  next: readonly Id[],
): Id[] {
  const prior = base ?? [];
  const at = new Map(prior.map((id, index) => [id, index]));
  const kept = new Set<string>(next);
  // A block whose predecessor changed was placed anew, so it is placed again.
  const placed = new Set(
    next.filter((id, index) => {
      const was = at.get(id);
      return was !== undefined && prior[was - 1] !== next[index - 1];
    }),
  );
  const result = current().filter((id) => (kept.has(id) || !at.has(id)) && !placed.has(id));
  const present = new Set<string>(result);
  for (const [index, id] of next.entries()) {
    if (present.has(id)) continue;
    const previous = next.slice(0, index).findLast((candidate) => present.has(candidate));
    result.splice(previous === undefined ? 0 : result.indexOf(previous) + 1, 0, id);
    present.add(id);
  }
  return result;
}

/** The title each splice leaves, each against the title the previous one left. */
function spliced(title: string, splices: readonly Infer<typeof textSpliceValidator>[]): string {
  const current = Array.from(title);
  for (const { index, delete: count, insert } of splices) {
    if (index < 0 || count < 0 || index + count > current.length)
      throw new Error("A splice lies outside the title.");
    current.splice(index, count, ...Array.from(insert));
  }
  return current.join("");
}

// Convex keeps this module's evaluated context for the next call it serves, so a warm call
// evaluates no module; the module keeps no state.
export const experimental_reuseContext = true;
