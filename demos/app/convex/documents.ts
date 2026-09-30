import { docField, textField, type TextEditor } from "@estifanos-sh/convex-embedded/server";
import {
  paginationOptsValidator,
  paginationResultValidator,
  type PaginationOptions,
} from "convex/server";
import { type GenericId, type Infer, type Value, v } from "convex/values";

import { replicated } from "./embedded";
import { editResultValidator, editValidator, Script, tokenValidator } from "./lib/edits";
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

const scalarRunValidator = v.object({
  operationId: tokenValidator,
  scalarOffset: v.number(),
  count: v.number(),
});

const textAnchorValidator = v.union(
  v.object({ type: v.union(v.literal("start"), v.literal("end")) }),
  v.object({
    type: v.union(v.literal("before"), v.literal("after")),
    anchor: v.object({ operationId: tokenValidator, scalarOffset: v.number() }),
  }),
);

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
 * Document metadata without the document body. `title` is a merge string: it backs the search
 * index, which searches its rendered text, and no database index.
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

/** Every document, most recently updated first, a page at a time. */
export const list = replicated.query({
  merge: { documents: ["title"] },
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
  merge: { documents: ["title"] },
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
  if (
    !Number.isSafeInteger(options.numItems) ||
    options.numItems < 1 ||
    options.numItems > MAX_DOCUMENTS
  ) {
    throw new Error(`A page holds 1 to ${MAX_DOCUMENTS} documents.`);
  }
  return options;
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
 * travels here at all; it moves through {@link editBody}.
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
      await splice(ctx.db.field("documents", args.id, "title"), existing.title, args.splices);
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

/** The open title holds `title` live; its edits go through `editTitle`. */
export const title = replicated.query({
  merge: { documents: [] },
  args: { id: v.id("documents") },
  returns: textFieldValidator,
  handler: async (ctx, args) => {
    requireCanEdit(await ctx.db.get(args.id));
    return textField("documents", args.id, "title");
  },
});

/**
 * One edit of the title, in stable positions the client read: retract `scalars`, then insert
 * `text` at `at`. Returns the insertion's identity, which names its scalars as
 * `{ operationId, scalarOffset }`, or `null` when nothing was inserted.
 */
export const editTitle = replicated.mutation({
  merge: { documents: [] },
  args: {
    id: v.id("documents"),
    scalars: v.array(scalarRunValidator),
    at: textAnchorValidator,
    text: v.string(),
  },
  returns: v.union(tokenValidator, v.null()),
  handler: async (ctx, args) => {
    requireCanEdit(await ctx.db.get(args.id));
    const title = ctx.db.field("documents", args.id, "title");
    if (args.scalars.length > 0) await title.retract({ scalars: args.scalars });
    const written =
      args.text.length > 0 ? await title.insert({ at: args.at, text: args.text }) : null;
    return written === null ? null : { bytes: written.id.bytes, key: written.id.key };
  },
});

/**
 * The open editor holds `body` live and sends its edits through `editBody`; both check the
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

/**
 * Runs one script of body edits as one group, and returns what each edit returned: the
 * identities the client binds and anchors its next edit on.
 */
export const editBody = replicated.mutation({
  merge: { documents: [] },
  args: { id: v.id("documents"), edits: v.array(editValidator) },
  returns: v.array(editResultValidator),
  handler: async (ctx, args) => {
    requireCanEdit(await ctx.db.get(args.id));
    return await new Script(ctx.db.field("documents", args.id, "body")).run(args.edits);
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

type Selector = { operationId: { bytes: ArrayBuffer; key: string }; scalarOffset: number };

/**
 * Applies index splices, each against the title the previous one left, as stable positions: a
 * scalar the title held before this mutation is found by `locate` at its original index, and one
 * an earlier splice inserted is named by the identity that insertion returned.
 */
async function splice(
  title: TextEditor,
  before: string,
  splices: readonly Infer<typeof textSpliceValidator>[],
): Promise<void> {
  const current: (number | Selector)[] = Array.from(before, (_, index) => index);
  const resolve = async (entry: number | Selector): Promise<Selector> => {
    if (typeof entry !== "number") return entry;
    const located = await title.locate({ index: entry });
    if (located === null) throw new Error("The title changed under the splice.");
    return located.id;
  };
  for (const { index, delete: count, insert } of splices) {
    if (index < 0 || count < 0 || index + count > current.length)
      throw new Error("A splice lies outside the title.");
    const removed = await Promise.all(current.slice(index, index + count).map(resolve));
    if (removed.length > 0) await title.retract({ scalars: runs(removed) });
    const inserted = Array.from(insert);
    let written: Selector[] = [];
    if (inserted.length > 0) {
      const next = current[index + count];
      const previous = current[index - 1];
      const at =
        previous !== undefined
          ? { type: "after" as const, anchor: await resolve(previous) }
          : next !== undefined
            ? { type: "before" as const, anchor: await resolve(next) }
            : { type: "start" as const };
      const { id } = await title.insert({ at, text: insert });
      written = inserted.map((_, scalarOffset) => ({ operationId: id, scalarOffset }));
    }
    current.splice(index, count, ...written);
  }
}

function runs(scalars: readonly Selector[]) {
  const result: (Selector & { count: number })[] = [];
  for (const scalar of scalars) {
    const last = result.at(-1);
    if (
      last &&
      last.operationId.key === scalar.operationId.key &&
      last.scalarOffset + last.count === scalar.scalarOffset
    )
      last.count++;
    else result.push({ ...scalar, count: 1 });
  }
  return result;
}
