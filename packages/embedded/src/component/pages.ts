import { v, type Infer } from "convex/values";

import type { Single } from "../../../../docs/spec/queries/pagination.yaml";
import type { Stand, Stateless } from "../../../../docs/spec/sync/pages.yaml";
import type { Ranked } from "../../../../docs/spec/sync/peers.yaml";

const orderValidator = () => v.union(v.literal("asc"), v.literal("desc"));

/**
 * A page's paginated read ({@link Single}): the keys `lo < key <= hi` it covered, the
 * boundary its successor starts from (`edge`, `null` once done) and how many rows it returned.
 */
export const readValidator = () =>
  v.object({
    table: v.string(),
    lo: v.bytes(),
    hi: v.bytes(),
    page: v.object({
      order: orderValidator(),
      edge: v.union(v.bytes(), v.null()),
      rows: v.number(),
    }),
  });

/** The row a local pagination cursor stands after, or a deployment's cursor ({@link Stand}). */
export const boundaryValidator = () =>
  v.union(
    v.object({
      rowId: v.string(),
      values: v.array(
        v.union(
          v.object({ field: v.string(), value: v.any() }),
          v.object({ field: v.string(), missing: v.literal(true) }),
        ),
      ),
    }),
    v.object({ cursor: v.string() }),
  );

const pageFields = () => ({
  query: v.string(),
  args: v.any(),
  cursor: v.union(v.string(), v.null()),
  endCursor: v.union(v.string(), v.null()),
  order: v.optional(orderValidator()),
  lo: v.optional(v.bytes()),
  hi: v.optional(v.bytes()),
  edge: v.optional(v.union(v.bytes(), v.null())),
  /**
   * What a pending or refused page counts past `cursor`: the rows an open still owes, which its
   * re-run reads by count.
   */
  rows: v.optional(v.number()),
  /** The row a pending open's device pinned its end past, which its re-run counts its rows to. */
  pin: v.optional(boundaryValidator()),
  /** A device's boundary the page starts past, until a run resolves it to `cursor`. */
  boundary: v.optional(boundaryValidator()),
  /** A pending page: the rest of a tiling, which its device re-runs to tile it. */
  dirty: v.boolean(),
});

/** A page's span as a read answers it and its device holds it ({@link Stateless}). */
export const pageInputValidator = () => v.object(pageFields());

export type PageInput = Infer<ReturnType<typeof pageInputValidator>>;

/** {@link Ranked} */
export const unitsValidator = () =>
  v.array(
    v.object({
      table: v.string(),
      rowId: v.string(),
      units: v.array(
        v.object({
          unit: v.string(),
          marks: v.bytes(),
          sources: v.bytes(),
          cells: v.array(v.object({ cell: v.string(), source: v.number() })),
          epoch: v.optional(v.bytes()),
        }),
      ),
    }),
  );
export type Units = Infer<ReturnType<typeof unitsValidator>>;
