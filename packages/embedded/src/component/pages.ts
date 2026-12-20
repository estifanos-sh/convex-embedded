import { v, type Infer } from "convex/values";

import type { Single } from "../../../../docs/spec/queries/pagination.yaml";
import type { Stand, Stateless } from "../../../../docs/spec/sync/pages.yaml";

const orderValidator = () => v.union(v.literal("asc"), v.literal("desc"));

/** {@link Single} */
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

/** {@link Stand} */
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
  /** docs/spec/sync/pages.yaml, Owed */
  rows: v.optional(v.number()),
  /** docs/spec/sync/pages.yaml, Owed */
  pin: v.optional(boundaryValidator()),
  boundary: v.optional(boundaryValidator()),
  dirty: v.boolean(),
});

/** {@link Stateless} */
export const pageInputValidator = () => v.object(pageFields());

export type PageInput = Infer<ReturnType<typeof pageInputValidator>>;
