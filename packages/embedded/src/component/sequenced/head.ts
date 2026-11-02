import { v } from "convex/values";

import { searchValidator } from "./handles";
import type { Author } from "../../../../../docs/spec/search/versions.yaml";
import type { Carried as HeadPages } from "../../../../../docs/spec/storage/component/heads.md";
import type { Root } from "../../../../../docs/spec/storage/component/rendered.md";
import type { Marked } from "../../../../../docs/spec/sync/drift.yaml";

/** {@link Root} */
export const ropeValidator = v.object({
  next: v.optional(v.number()),
  json: v.optional(v.boolean()),
  text: v.optional(v.string()),
  parts: v.optional(v.array(v.number())),
  counts: v.optional(v.array(v.number())),
  shapes: v.optional(v.array(v.number())),
});

/**
 * A field's head row (`heads`), as `schema.ts` defines its table; `search` is {@link Author}'s,
 * `carried` {@link HeadPages}'s, `mark` {@link Marked}'s.
 */
export const headFields = {
  field: v.string(),
  /** The field's declared kind (`sequence/schema.ts` `Kind`); a text when absent. */
  kind: v.optional(v.any()),
  seq: v.number(),
  count: v.number(),
  /**
   * The writer of the newest entry (a Head's, the writer of the record it was written for), and
   * the newest seq any other writer's entry holds.
   */
  last: v.optional(v.object({ writer: v.string(), seq: v.number() })),
  prior: v.number(),
  /** Log rows collected. */
  dropped: v.number(),
  /** A text's floor at which its last batch left no tombstone a drop or purge may take. */
  swept: v.optional(v.number()),
  /**
   * A text's least seq a run was dropped at that its order still holds: no purge is due while the
   * floor is below it. Absent when it holds none.
   */
  droppedAt: v.optional(v.number()),
  /**
   * The stored pages a `B` at its head reads whole: a text's view pages, any other kind's every
   * page its tops reach.
   */
  pages: v.optional(v.number()),
  /** Any other kind's: those pages' bytes, which a compile reads again by key. */
  bytes: v.optional(v.number()),
  /**
   * The rows its version reaches and their bytes, as Convex counts them: every page of its trees,
   * its `ids` rows and its rendered copy's nodes. Absent on a head written before it was counted.
   */
  stored: v.optional(v.object({ rows: v.number(), bytes: v.number() })),
  /**
   * Of those, its rendered copy's, which a read of its value takes whole: a text's view pages, any
   * other kind's rendered nodes.
   */
  shown: v.optional(v.object({ rows: v.number(), bytes: v.number() })),
  /** A text's version tops at its seq (`sequence/v2/roots.ts`): the order's and the view's. */
  roots: v.optional(v.bytes()),
  /** Any other kind's version tops at its seq (`Field.persist`), whose pages it reads in part. */
  tops: v.optional(v.bytes()),
  /** Beside them, its history containers' overrides and marks (`Field.lists`). */
  lists: v.optional(v.bytes()),
  carried: v.optional(v.bytes()),
  root: v.optional(v.bytes()),
  rendered: v.optional(ropeValidator),
  mark: v.optional(v.bytes()),
  /** A field's row and its name there: a hosted read of a row reads its fields' heads. */
  table: v.optional(v.string()),
  rowId: v.optional(v.string()),
  name: v.optional(v.string()),
  /** The id a replica minted for the row, its lineage, where that is not `rowId`. */
  lineage: v.optional(v.string()),
  /**
   * Where a searched text's versions go: the row and field
   * they copy, which each placement that moves the text writes in its own transaction through the
   * handles its caller was handed.
   */
  search: v.optional(searchValidator),
};

/**
 * A head row as a hosted read hands it to the write that places on it (`Hosted.read`): its id as
 * a string, since the application it passes through names no component table.
 */
export const headValidator = v.object({
  _id: v.string(),
  _creationTime: v.number(),
  ...headFields,
});

/** The version of a head a snapshot reads (`snapshots`), as `schema.ts` defines its table. */
export const versionFields = {
  field: v.string(),
  /** The opening replica's writer, in hex. */
  writer: v.string(),
  seq: v.number(),
  /** A text's version tops at `seq` (`sequence/v2/roots.ts`). */
  roots: v.optional(v.bytes()),
  /** Any other kind's version tops at `seq` (`Field.persist`). */
  tops: v.optional(v.bytes()),
  count: v.number(),
};
