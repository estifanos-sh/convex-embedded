import {
  paginationOptsValidator,
  paginationResultValidator,
  type PaginationOptions,
} from "convex/server";
import { e } from "@estifanos-sh/convex-embedded/values";
import { type GenericId, type Infer, v } from "convex/values";

import { internal } from "./_generated/api";
import { replicated } from "./_embedded/documents";
import { read as readTime } from "./time";

const documentValidator = v.object({
  _creationTime: v.number(),
  _id: v.id("documents"),
  body: v.array(v.id("blocks")),
  reviewer: v.optional(v.string()),
  slug: v.string(),
  status: v.optional(v.union(v.literal("draft"), v.literal("review"), v.literal("published"))),
  title: v.string(),
  updatedAt: v.number(),
});

export type Note = Infer<typeof documentValidator>;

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
 * Documents, each returned whole, so a device holds them: every other query and mutation of a
 * document then runs offline over the row (docs/content/guide/functions.md, Where the device
 * differs). `title` is a merge string: it backs the search index, which searches its rendered
 * text, and no database index. `slug` is an opaque indexed selector for remote replication tests;
 * the demos use the merge title as the document's visible name.
 */
export const read = replicated.query({
  args: {
    id: v.id("documents").optional(),
    slug: v.string().optional(),
    limit: v.number().optional(),
    prefix: v.string().optional(),
  },
  returns: v.array(documentValidator),
  handler: async (ctx, args) => {
    if (args.id !== undefined) {
      const document = await ctx.db.get(args.id);
      return document ? [document] : [];
    }
    if (args.slug !== undefined) {
      const slug = args.slug;
      const document = await ctx.db
        .query("documents")
        .withIndex("by_slug", (q) => q.eq("slug", slug))
        .unique();
      return document ? [document] : [];
    }
    const limit = documentLimit(args.limit);
    if (args.prefix !== undefined) {
      const prefix = args.prefix;
      return await ctx.db
        .query("documents")
        .withIndex("by_slug", (q) => q.gte("slug", prefix).lt("slug", `${prefix}\uffff`))
        .take(limit);
    }
    return await ctx.db.query("documents").withIndex("by_updatedAt").order("desc").take(limit);
  },
});

/** Every document, most recently updated first, a page at a time. */
export const list = replicated.query({
  args: { paginationOpts: paginationOptsValidator },
  returns: paginationResultValidator(documentValidator),
  handler: async (ctx, args) =>
    await ctx.db
      .query("documents")
      .withIndex("by_updatedAt")
      .order("desc")
      .paginate(pageOptions(args.paginationOpts)),
});

/** The documents whose collaborative title matches `query`, most relevant first, a page at a time. */
export const search = replicated.query({
  args: { query: v.string(), paginationOpts: paginationOptsValidator },
  returns: paginationResultValidator(documentValidator),
  handler: async (ctx, args) =>
    await ctx.db
      .query("documents")
      .withSearchIndex("search_title", (q) => q.search("title", args.query))
      .paginate(pageOptions(args.paginationOpts)),
});

function pageOptions(options: PaginationOptions): PaginationOptions {
  return { ...options, numItems: Math.min(options.numItems, MAX_DOCUMENTS) };
}

function documentLimit(value: number | undefined): number {
  if (value === undefined) return 40;
  if (!Number.isFinite(value)) throw new Error("limit must be a finite number.");
  return Math.min(MAX_DOCUMENTS, Math.max(1, Math.trunc(value)));
}

/**
 * Persist a document's metadata. Without `id`, inserts a new document whose `title` seeds the merge
 * string and whose `body` starts as an empty list. With `id`, the arguments must carry
 * exactly one write intent: `splices` against the collaborative `title`, a `slug` change, or an
 * `updatedAt` patch. Combining intents throws rather than silently dropping the extra fields, and
 * an `id` that names no intent throws too. `title` is create-only once a document exists — an
 * existing title changes through `splices` here or through {@link editTitle} — and `body` never
 * travels here at all; it moves through the block functions (`blocks.ts`).
 */
export const write = replicated.mutation({
  args: {
    id: v.id("documents").optional(),
    slug: v.string().optional(),
    title: v.string().optional(),
    updatedAt: v.number().optional(),
    splices: v.array(textSpliceValidator).optional(),
  },
  returns: documentValidator,
  handler: async (ctx, args) => {
    if (args.id === undefined) {
      const id = await ctx.db.insert("documents", {
        body: [],
        slug: args.slug ?? "untitled",
        title: args.title ?? "Untitled",
        updatedAt: args.updatedAt ?? readTime(),
      });
      await ctx.db.insert("meta", { documentId: id, likes: 0, tags: [] });
      const created = await ctx.db.get(id);
      if (!created) throw new Error("Document was not created.");
      return created;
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
    return updated;
  },
});

/** A document by id, for the replicated functions that check one before they write it. */
export const held = replicated.internalQuery({
  args: { id: v.id("documents") },
  returns: v.union(documentValidator, v.null()),
  handler: async (ctx, args) => await ctx.db.get(args.id),
});

/**
 * The title as the editor shows it, written whole: the engine writes what changed, and merges it
 * with every concurrent edit.
 */
export const editTitle = replicated.mutation({
  args: { id: v.id("documents"), title: e.text() },
  returns: v.null(),
  handler: async (ctx, args) => {
    const document = await ctx.runQuery(internal.documents.held, { id: args.id });
    requireCanEdit(document);
    await ctx.db.patch(args.id, { title: args.title });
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

/** The order of a document's top-level blocks. */
export const outline = replicated.query({
  args: { id: v.id("documents") },
  returns: v.array(v.id("blocks")),
  handler: async (ctx, args) => {
    const document = await ctx.db.get(args.id);
    requireCanEdit(document);
    return document.body;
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
