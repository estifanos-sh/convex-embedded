import { v, type Infer } from "convex/values";

import { replicated } from "./embedded";
import {
  body as documentsBody,
  editBody as documentsEditBody,
  del as documentsDel,
  read as documentsRead,
  write as documentsWrite,
} from "../../../../../demos/app/convex/documents";
import {
  type EditResult,
  editResultValidator,
  editValidator,
  Script,
} from "../../../../../demos/app/convex/lib/edits";

/** Mirrors the demo's own (unexported) summary shape: metadata without the document `body`. */
const documentSummaryValidator = v.object({
  _creationTime: v.number(),
  _id: v.id("documents"),
  slug: v.string(),
  title: v.string(),
  updatedAt: v.number(),
});

type DocumentRow = Infer<typeof documentSummaryValidator>;

/**
 * The static bundler manifest lists only inline `replicated.<builder>` registrations and never
 * follows `export *`, yet the packaged browser worker gates every root call on that manifest.
 * Re-declare the demo's handlers as canonical registrations that delegate to the demo's own
 * handlers, so the browser build carries first-class document manifest entries while exercising
 * the demo's real behavior rather than a copy.
 */
export function delegate<Ctx, Args, Result>(registration: unknown, ctx: Ctx, args: Args): Result {
  const handler = (registration as { __embeddedHandler?: (ctx: Ctx, args: Args) => Result })
    .__embeddedHandler;
  if (handler === undefined) {
    throw new Error("Embedded registration is missing its captured handler.");
  }
  return handler(ctx, args);
}

const textSpliceValidator = v.object({
  base: v.string().optional(),
  delete: v.number(),
  index: v.number(),
  insert: v.string(),
});

const documentFieldCapabilityValidator = v.object({
  field: v.string(),
  kind: v.literal("docField"),
  rowId: v.string(),
  table: v.string(),
});

export const read = replicated.query({
  // Mirrors the demo's own declaration: `body` is not disclosed through the metadata list.
  merge: { documents: ["title"] },
  args: {
    id: v.id("documents").optional(),
    slug: v.string().optional(),
    limit: v.number().optional(),
    prefix: v.string().optional(),
  },
  returns: v.array(documentSummaryValidator),
  handler: (ctx, args): Promise<DocumentRow[]> => delegate(documentsRead, ctx, args),
});

export const write = replicated.mutation({
  args: {
    id: v.id("documents").optional(),
    slug: v.string().optional(),
    title: v.string().optional(),
    updatedAt: v.number().optional(),
    splices: v.array(textSpliceValidator).optional(),
  },
  returns: documentSummaryValidator,
  handler: (ctx, args): Promise<DocumentRow> => delegate(documentsWrite, ctx, args),
});

export const del = replicated.mutation({
  args: { id: v.id("documents") },
  returns: v.null(),
  handler: (ctx, args): Promise<null> => delegate(documentsDel, ctx, args),
});

export const body = replicated.query({
  merge: { documents: [] },
  args: { id: v.id("documents") },
  returns: documentFieldCapabilityValidator,
  handler: (ctx, args): Promise<Infer<typeof documentFieldCapabilityValidator>> =>
    delegate(documentsBody, ctx, args),
});

export const editBody = replicated.mutation({
  // The edit discloses no merge field, so the body is never rendered.
  merge: { documents: [] },
  args: { id: v.id("documents"), edits: v.array(editValidator) },
  returns: v.array(editResultValidator),
  handler: (ctx, args): Promise<EditResult[]> => delegate(documentsEditBody, ctx, args),
});

/**
 * One mutation editing the body and the title together: both fields' groups commit, settle and
 * roll back as one. Neither discloses a merge field.
 */
export const edit = replicated.mutation({
  merge: { documents: [] },
  args: { id: v.id("documents"), body: v.array(editValidator), title: v.string() },
  returns: v.array(editResultValidator),
  handler: async (ctx, args) => {
    const results = await new Script(ctx.db.field("documents", args.id, "body")).run(args.body);
    await ctx.db
      .field("documents", args.id, "title")
      .insert({ at: { type: "end" }, text: args.title });
    return results;
  },
});

/** The title's own edit: `text` appended at its end. */
export const appendTitle = replicated.mutation({
  merge: { documents: [] },
  args: { id: v.id("documents"), text: v.string() },
  returns: v.null(),
  handler: async (ctx, args) => {
    await ctx.db
      .field("documents", args.id, "title")
      .insert({ at: { type: "end" }, text: args.text });
    return null;
  },
});
