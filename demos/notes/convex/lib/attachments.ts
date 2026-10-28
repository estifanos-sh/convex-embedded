import type { ReplicatedDataModel } from "@estifanos-sh/convex-embedded/schema";
import type { EmbeddedMutationCtx, EmbeddedQueryCtx } from "@estifanos-sh/convex-embedded/server";
import type { GenericId } from "convex/values";

import type schema from "../schema";

type QueryCtx = EmbeddedQueryCtx<Pick<ReplicatedDataModel<typeof schema>, "attachments">>;

export async function attachmentByToken(db: Pick<QueryCtx["db"], "query">, token: string) {
  return await db
    .query("attachments")
    .withIndex("by_token", (query) => query.eq("token", token))
    .unique();
}

export async function attachmentUrl(
  db: Pick<QueryCtx["db"], "query">,
  storage: Pick<QueryCtx["storage"], "getUrl">,
  token: string,
) {
  const attachment = await attachmentByToken(db, token);
  return attachment ? await storage.getUrl(attachment.storageId) : null;
}

type MutationCtx = EmbeddedMutationCtx<
  Pick<ReplicatedDataModel<typeof schema>, "attachments" | "documents">
>;

/** A stored file attached to a document under a client's token. */
export type Attachment = {
  contentType: string;
  documentId: GenericId<"documents">;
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
 * Attaches the stored file to its document under `token`, once its size and type are the ones
 * uploaded; attaching the same file under the same token again is the one attachment.
 */
export async function attach(ctx: MutationCtx, args: Attachment): Promise<string> {
  if (!(await ctx.db.get(args.documentId))) throw new Error("Document not found.");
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
      existing.documentId === args.documentId &&
      existing.storageId === args.storageId &&
      existing.name === args.name &&
      existing.size === args.size &&
      existing.contentType === args.contentType
    ) {
      return existing.token;
    }
    throw new Error("Attachment token is already in use.");
  }
  const storageAttachment = await ctx.db
    .query("attachments")
    .withIndex("by_storageId", (q) => q.eq("storageId", args.storageId))
    .unique();
  if (storageAttachment) throw new Error("The file is already attached.");
  await ctx.db.insert("attachments", args);
  return args.token;
}
