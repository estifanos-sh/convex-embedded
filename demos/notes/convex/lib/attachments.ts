import type { ReplicatedDataModel } from "@estifanos-sh/convex-embedded/schema";
import type { EmbeddedQueryCtx } from "@estifanos-sh/convex-embedded/server";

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
