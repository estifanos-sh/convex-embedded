import { docField, textField } from "@estifanos-sh/convex-embedded/server";
import { type GenericId, type Infer, type Value, v } from "convex/values";

import { replicated } from "./embedded";
import { read as readTime } from "./time";

const summaryValidator = v.object({
  _creationTime: v.number(),
  _id: v.id("documents"),
  slug: v.string(),
  title: v.string(),
  updatedAt: v.number(),
});

export type DocumentSummary = Infer<typeof summaryValidator>;

const docFieldValidator = v.object({
  field: v.string(),
  kind: v.literal("docField"),
  rowId: v.string(),
  table: v.string(),
});

const textSpliceValidator = v.object({
  delete: v.number(),
  index: v.number(),
  insert: v.string(),
});

const textFieldValidator = v.object({
  field: v.string(),
  kind: v.literal("textField"),
  rowId: v.string(),
  table: v.string(),
});

/**
 * The largest page of documents the deployment can actually serve.
 *
 * A replicated query materializes every merge field of every row its handler read, and the component
 * counts those fields per row against a 128-field bound, so a table declaring two of them — `title`
 * and `body` — is bounded at 64 rows. Asking for more is not a longer list: the materialization
 * refuses and takes the whole query with it.
 */
const MAX_DOCUMENTS = 64;

function requireCanEdit<Document extends { _id: GenericId<"documents"> }>(
  document: Document | null,
): asserts document is Document {
  if (!document) throw new Error("Document not found.");
}

/**
 * Document metadata without the document body. `title` is a merge string, so it cannot back an index.
 * `slug` is an opaque indexed selector for remote replication tests; the demos use the merge title
 * as the document's visible name.
 */
export const read = replicated.query({
  merge: { documents: ["title"] },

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
 * existing title changes through `splices` here or its open field ({@link title} and
 * {@link updateTitle}) — and `body` never travels here at all; it moves through {@link body} and
 * {@link updateBody}.
 */
export const write = replicated.mutation({
  // A title splice reads the title it edits; the body never shapes it.
  merge: { documents: ["title"] },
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
      for (const splice of args.splices) {
        await ctx.db.text.splice("documents", args.id, "title", {
          index: splice.index,
          delete: splice.delete,
          insert: splice.insert,
        });
      }
      await ctx.db.patch(args.id, { updatedAt: readTime() });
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

/** The open title holds `title` live and sends its edits through `updateTitle`. */
export const title = replicated.query({
  merge: { documents: [] },
  args: { id: v.id("documents") },
  returns: textFieldValidator,
  handler: async (ctx, args) => {
    requireCanEdit(await ctx.db.get(args.id));
    return textField("documents", args.id, "title");
  },
});

export const updateTitle = replicated.mutation({
  merge: { documents: [] },
  args: { id: v.id("documents"), update: v.bytes() },
  returns: v.null(),
  handler: async (ctx, args) => {
    requireCanEdit(await ctx.db.get(args.id));
    await ctx.db.field.merge("documents", args.id, "title", { update: args.update });
    await ctx.db.patch(args.id, { updatedAt: readTime() });
    return null;
  },
});

/**
 * The open editor holds `body` live and sends its updates through `updateBody`; both check the
 * document exists first. This demo has no accounts, so that is the whole authorization.
 */
export const body = replicated.query({
  merge: { documents: [] },
  args: { id: v.id("documents") },
  returns: docFieldValidator,
  handler: async (ctx, args) => {
    requireCanEdit(await ctx.db.get(args.id));
    return docField<Record<string, Value>>("documents", args.id, "body");
  },
});

export const updateBody = replicated.mutation({
  merge: { documents: [] },
  args: { id: v.id("documents"), update: v.bytes() },
  returns: v.null(),
  handler: async (ctx, args) => {
    requireCanEdit(await ctx.db.get(args.id));
    await ctx.db.field.merge("documents", args.id, "body", { update: args.update });
    return null;
  },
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
    await ctx.db.delete(args.id);
    return null;
  },
});
