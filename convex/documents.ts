import { docField } from "@estifanos-sh/convex-embedded/server";
import { type GenericId, type Infer, v } from "convex/values";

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

const capabilityValidator = v.object({
  field: v.string(),
  kind: v.literal("docField"),
  rowId: v.string(),
  table: v.string(),
});

const textSpliceValidator = v.object({
  base: v.optional(v.string()),
  delete: v.number(),
  index: v.number(),
  insert: v.string(),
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

/**
 * This demo has no accounts, so every existing document is editable and authorization reduces to
 * proving the row exists. `body` and `bodyApply` each run this for themselves, and neither takes a
 * table or field argument, so a caller can never widen either one past `documents.body`.
 */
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
    id: v.optional(v.id("documents")),
    slug: v.optional(v.string()),
    limit: v.optional(v.number()),
    prefix: v.optional(v.string()),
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
 * existing title changes only through `splices` — and `body` never travels here at all; it moves
 * through {@link body} and {@link bodyApply}.
 */
export const write = replicated.mutation({
  // A title splice is checked against the title it was written over; the body never shapes it.
  merge: { documents: ["title"] },
  args: {
    id: v.optional(v.id("documents")),
    slug: v.optional(v.string()),
    title: v.optional(v.string()),
    updatedAt: v.optional(v.number()),
    splices: v.optional(v.array(textSpliceValidator)),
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
          base: splice.base,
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

/**
 * The capability addresses exactly one authorized field.
 */
export const body = replicated.query({
  // The handler reads ownership columns only. The capability it returns discloses the body for
  // replication: the open editor holds this query live, and it carries the body's history.
  merge: { documents: [] },
  args: { id: v.id("documents") },
  returns: capabilityValidator,
  handler: async (ctx, args) => {
    const document = await ctx.db.get(args.id);
    requireCanEdit(document);
    return docField<typeof document.body>("documents", args.id, "body");
  },
});

/**
 * Second authorization boundary: re-checks the same field before forwarding one opaque collaborative document
 * update to the merge writer. The update is the whole write — the projection it produces is
 * recomputed from the field's own causal state. `updatedAt` deliberately does not move here: a
 * body keystroke must not rewrite the indexed column the document list is ordered by.
 */
export const bodyApply = replicated.mutation({
  args: {
    id: v.id("documents"),
    update: v.bytes(),
  },
  // The handler reads ownership columns only; materializing `body` here would replay the field's
  // whole history on the deployment for every keystroke group.
  merge: { documents: [] },
  returns: v.null(),
  handler: async (ctx, args) => {
    const document = await ctx.db.get(args.id);
    requireCanEdit(document);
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
