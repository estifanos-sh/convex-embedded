import { paginationOptsValidator } from "convex/server";
import { type Infer, v } from "convex/values";

import { remote } from "./embedded";
import {
  create as hostedCreate,
  get as hostedGet,
  list as hostedList,
  remove as hostedRemove,
  restore as hostedRestore,
} from "../../../../../convex/rev";
import { revValidator } from "../../../../../convex/lib/revision";

const restoredDocumentValidator = v.object({
  _creationTime: v.number(),
  _id: v.id("documents"),
  slug: v.string(),
  updatedAt: v.number(),
});

export const create = remote.mutation({
  args: { id: v.id("documents") },
  returns: revValidator,
  handler: (ctx, args): Promise<Infer<typeof revValidator>> => delegate(hostedCreate, ctx, args),
});

export const get = remote.query({
  args: { id: v.id("documents"), revId: v.string() },
  returns: v.union(revValidator, v.null()),
  handler: (ctx, args): Promise<Infer<typeof revValidator> | null> =>
    delegate(hostedGet, ctx, args),
});

export const list = remote.query({
  args: {
    where: v.optional(v.object({ id: v.optional(v.id("documents")) })),
    paginationOpts: paginationOptsValidator,
  },
  returns: v.any(),
  handler: (ctx, args): Promise<unknown> => delegate(hostedList, ctx, args),
});

export const restore = remote.mutation({
  args: { id: v.id("documents"), revId: v.string() },
  returns: v.object({ document: restoredDocumentValidator, rev: revValidator }),
  handler: (
    ctx,
    args,
  ): Promise<{
    document: Infer<typeof restoredDocumentValidator>;
    rev: Infer<typeof revValidator>;
  }> => delegate(hostedRestore, ctx, args),
});

export const remove = remote.mutation({
  args: { id: v.id("documents"), revId: v.string(), numItems: v.number() },
  returns: v.object({ deleted: v.number(), isDone: v.boolean() }),
  handler: (ctx, args): Promise<{ deleted: number; isDone: boolean }> =>
    delegate(hostedRemove, ctx, args),
});

function delegate<Ctx, Args, Result>(registration: unknown, ctx: Ctx, args: Args): Result {
  const handler = (registration as { __embeddedHandler?: (ctx: Ctx, args: Args) => Result })
    .__embeddedHandler;
  if (handler === undefined)
    throw new Error("Embedded registration is missing its captured handler.");
  return handler(ctx, args);
}
