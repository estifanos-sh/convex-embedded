import { ConvexError, type GenericId } from "convex/values";

import { kind, member } from "./access";
import type { MutationCtx, QueryCtx } from "../_embedded/blocks";

export async function attachmentByToken(db: Pick<QueryCtx["db"], "query">, token: string) {
  return await db
    .query("files")
    .withIndex("by_token", (query) => query.eq("token", token))
    .unique();
}

export async function attachmentUrl(
  db: Pick<QueryCtx["db"], "query">,
  storage: Pick<QueryCtx["storage"], "getUrl">,
  token: string,
) {
  const attachment = await attachmentByToken(db, token);
  if (attachment === null) return null;
  return await storage.getUrl("file" in attachment ? attachment.file : attachment.sealed);
}

/** A stored file attached to a shared page under a client's token. */
export type Attachment = {
  contentType: string;
  space: GenericId<"spaces">;
  page: GenericId<"pages">;
  name: string;
  size: number;
  storageId: GenericId<"_storage">;
  token: string;
};

/** Where a page reads an attachment: the embedded file route, by its token. */
export function attachmentPath(token: string): string {
  return `/__convex_embedded/file/${encodeURIComponent(token)}`;
}

/**
 * Attaches the stored file to its page under `token`, once its size and type are the ones
 * uploaded; attaching the same file under the same token again is the one attachment.
 */
export async function attach(ctx: MutationCtx, args: Attachment): Promise<string> {
  await member(ctx, args.space, "editor");
  if ((await kind(ctx, args.space)) === "private")
    throw new ConvexError({ code: "SEALED", field: "file" });
  const page = await ctx.db.get(args.page);
  if (page === null || page.space !== args.space) throw new Error("Page not found.");
  if (!Number.isSafeInteger(args.size) || args.size < 0 || args.size > 8 * 1024 * 1024) {
    throw new Error("Attachments must be 8 MB or smaller.");
  }
  const file = await ctx.db.system.get(args.storageId);
  if (!file) throw new Error("The uploaded file is unavailable.");
  if (file.size !== args.size) throw new Error("The uploaded file size does not match.");
  if (file.contentType !== undefined && file.contentType !== args.contentType) {
    throw new Error("The uploaded file type does not match.");
  }
  const existing = await attachmentByToken(ctx.db, args.token);
  if (existing) {
    if (
      "file" in existing &&
      existing.page === args.page &&
      existing.file === args.storageId &&
      existing.name === args.name &&
      existing.size === args.size &&
      existing.contentType === args.contentType
    ) {
      return existing.token;
    }
    throw new Error("Attachment token is already in use.");
  }
  const storageAttachment = await ctx.db
    .query("files")
    .withIndex("by_file", (q) => q.eq("file", args.storageId))
    .unique();
  if (storageAttachment) throw new Error("The file is already attached.");
  const { storageId, ...rest } = args;
  await ctx.db.insert("files", { ...rest, file: storageId });
  return args.token;
}
