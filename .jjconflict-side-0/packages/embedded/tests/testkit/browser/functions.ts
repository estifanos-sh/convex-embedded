import { makeFunctionReference } from "convex/server";

/**
 * `prefix` ranges over `slug`, never over `title`, so a caller tracking a row whose title a splice
 * has changed addresses it by `id`: the slug is fixed at create and stops matching the new title.
 */
export const listRootDocuments = makeFunctionReference<
  "query",
  { id?: string; limit?: number; prefix?: string },
  Array<{ _id: string; slug: string; title: string }>
>("documents:read");
