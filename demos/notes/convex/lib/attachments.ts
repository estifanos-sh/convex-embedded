import { ConvexError, type GenericId } from "convex/values";

import { member } from "./access";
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
  return await storage.getUrl(attachment.file);
}

/** A stored file attached to a page under a client's token. */
export type Attachment = {
  space: GenericId<"spaces">;
  page: GenericId<"pages">;
  token: string;
  file: GenericId<"_storage">;
};

/** Where a page reads an attachment: the embedded file route, by its token. */
export function attachmentPath(token: string): string {
  return `/__convex_embedded/file/${encodeURIComponent(token)}`;
}

/**
 * Attaches the stored file to its page under `token`, once it is 8 MB or smaller: plain in a
 * shared space, ciphertext in a private one (docs/spec/fields/sealed.yaml, File). Attaching the
 * same file under the same token again is the one attachment.
 */
export async function attach(ctx: MutationCtx, args: Attachment): Promise<string> {
  await member(ctx, args.space, "editor");
  const page = await ctx.db.get(args.page);
  if (page === null || page.space !== args.space) throw new Error("Page not found.");
  const file = await ctx.db.system.get(args.file);
  if (!file) throw new Error("The uploaded file is unavailable.");
  if (file.size > 8 * 1024 * 1024) throw new Error("Attachments must be 8 MB or smaller.");
  const existing = await attachmentByToken(ctx.db, args.token);
  if (existing) {
    if (existing.page === args.page && existing.file === args.file) return existing.token;
    throw new ConvexError({ code: "TOKEN_TAKEN", token: args.token });
  }
  await ctx.db.insert("files", args);
  return args.token;
}
