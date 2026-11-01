import { type Infer, v } from "convex/values";

import { capabilityValidator } from "./capabilities";
import { namedValidator } from "./lineage";
import type { Install } from "../../../../../docs/spec/fields/feeds.yaml";
import type { Marked } from "../../../../../docs/spec/sync/drift.yaml";

/** A run of consecutive counters, `low` through `high`. */
export const runValidator = v.object({ low: v.number(), high: v.number() });
export type Run = Infer<typeof runValidator>;

/** The row a field belongs to and the field's name in it: where its rendered value is filed. */
export const placeValidator = v.object({ table: v.string(), rowId: v.string(), field: v.string() });
export type Place = Infer<typeof placeValidator>;

export const snapshotPageValidator = v.object({
  pages: v.array(v.bytes()),
  next: v.bytes(),
  done: v.boolean(),
});

/** {@link Install}; `mark` is {@link Marked}'s. */
export const shownValidator = v.object({
  seq: v.number(),
  mark: v.optional(v.bytes()),
  root: v.bytes(),
  tops: v.bytes(),
  held: v.array(runValidator),
  capability: capabilityValidator,
  page: snapshotPageValidator,
  named: v.array(namedValidator),
});
