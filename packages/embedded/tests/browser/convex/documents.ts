import { v, type Infer } from "convex/values";

import { replicated } from "./embedded";
import {
  body as documentsBody,
  bodyApply as documentsBodyApply,
  del as documentsDel,
  read as documentsRead,
  write as documentsWrite,
} from "../../../../../convex/documents";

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
  base: v.optional(v.string()),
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
    id: v.optional(v.id("documents")),
    slug: v.optional(v.string()),
    limit: v.optional(v.number()),
    prefix: v.optional(v.string()),
  },
  returns: v.array(documentSummaryValidator),
  handler: (ctx, args): Promise<DocumentRow[]> => delegate(documentsRead, ctx, args),
});

export const write = replicated.mutation({
  args: {
    id: v.optional(v.id("documents")),
    slug: v.optional(v.string()),
    title: v.optional(v.string()),
    updatedAt: v.optional(v.number()),
    splices: v.optional(v.array(textSpliceValidator)),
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

export const bodyApply = replicated.mutation({
  // Mirrors `replicated.doc`: the apply discloses no merge field, so the body is never rendered.
  merge: { documents: [] },
  args: { id: v.id("documents"), update: v.bytes() },
  returns: v.null(),
  handler: (ctx, args): Promise<null> => delegate(documentsBodyApply, ctx, args),
});

/**
 * The title's own apply, and one mutation forwarding a body and a title update together: the
 * atomic boundary a multi-field `Transaction` commits through. Neither discloses a merge field.
 */
export const titleApply = replicated.mutation({
  merge: { documents: [] },
  args: { id: v.id("documents"), update: v.bytes() },
  returns: v.null(),
  handler: async (ctx, args) => {
    await ctx.db.field.merge("documents", args.id, "title", { update: args.update });
    return null;
  },
});

export const transactionApply = replicated.mutation({
  merge: { documents: [] },
  args: { id: v.id("documents"), body: v.bytes(), title: v.bytes() },
  returns: v.null(),
  handler: async (ctx, args) => {
    await ctx.db.field.merge("documents", args.id, "body", { update: args.body });
    await ctx.db.field.merge("documents", args.id, "title", { update: args.title });
    return null;
  },
});
