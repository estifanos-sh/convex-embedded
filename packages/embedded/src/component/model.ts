import { v } from "convex/values";

export const mergeKindValidator = v.union(
  v.literal("text"),
  v.literal("count"),
  v.literal("doc"),
  v.literal("set"),
);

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
 * A field's manifest as a page carries it (docs/laws/disclosure.md): its `fieldRef`, which names
 * the field for its life and every record and entry of it, and, for a field the page's run read,
 * the seq its head stood at and the capability the page discloses, from which a replica follows its
 * feed or opens its snapshot. A `lazy` entry is a field the query did not disclose: kind and ref
 * alone, so a replica can hold the field and nothing of it.
 */
export const pullMergeValidator = v.object({
  table: v.string(),
  rowId: v.string(),
  field: v.string(),
  kind: mergeKindValidator,
  ref: v.string(),
  lazy: v.literal(true).optional(),
  seq: v.number().optional(),
  cap: v.string().optional(),
});

/**
 * A row a replicated mutation wrote, as the fan finds what held it: its id, and each field its
 * table's indexes read, encoded as one `IndexKey` element. A deleted row has no keys.
 */
export const changedRowValidator = v.object({
  table: v.string(),
  id: v.string(),
  keys: v.array(v.object({ field: v.string(), key: v.bytes() })),
});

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
