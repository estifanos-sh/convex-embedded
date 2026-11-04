import { v } from "convex/values";

/** One authoritative row as a pull, a commit, and a settlement all carry it. */
export const changeValidator = v.union(
  v.object({
    op: v.literal("put"),
    table: v.string(),
    rowId: v.string(),
    fields: v.any(),
    plainHash: v.string(),
    /** The id the replica that inserted the row minted for it, which a pulling replica adopts. */
    lineage: v.optional(v.string()),
  }),
  v.object({ op: v.literal("del"), table: v.string(), rowId: v.string(), plainHash: v.string() }),
);

/**
 * `convex/server`'s `paginationOptsValidator`, restated so a replica running the component in the
 * browser never loads `convex/server`; it exports the same validator JSON, so the API is unchanged.
 */
export const paginationOptsValidator = v.object({
  numItems: v.number(),
  cursor: v.union(v.string(), v.null()),
  endCursor: v.optional(v.union(v.string(), v.null())),
  id: v.optional(v.number()),
  maximumRowsRead: v.optional(v.number()),
  maximumBytesRead: v.optional(v.number()),
});
