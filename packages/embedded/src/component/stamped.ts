import { v, type Infer } from "convex/values";

import type {
  Adopted,
  Epoch,
  Folded,
  Ids,
  Minted,
  Slices,
} from "../../../../docs/spec/sync/reset.md";

const place = {
  table: v.string(),
  after: v.number(),
  index: v.optional(v.number()),
};

/** {@link Slices}, {@link Ids}, {@link Minted} */
const resumeValidator = () =>
  v.union(
    v.object({ kind: v.literal("read"), ...place }),
    v.object({ kind: v.literal("clear"), ...place }),
    v.object({ kind: v.literal("remint"), ...place, id: v.optional(v.string()) }),
  );

/** {@link Slices}, {@link Folded} */
export const sliceStatusValidator = () =>
  v.union(
    v.object({ kind: v.literal("begun") }),
    ...resumeValidator().members,
    v.object({ kind: v.literal("parked"), ...place, field: v.string() }),
  );

/** {@link Slices} */
export type Resume = Infer<ReturnType<typeof resumeValidator>>;

/** {@link Epoch}, {@link Adopted} */
export const contractStatusValidator = () =>
  v.union(
    v.object({ kind: v.literal("begun"), epoch: v.string(), first: v.boolean() }),
    v.object({ kind: v.literal("unbegun") }),
    v.object({ kind: v.literal("reset"), epoch: v.optional(v.string()) }),
  );

export type ContractStatus = Infer<ReturnType<typeof contractStatusValidator>>;

export type SliceStatus = Infer<ReturnType<typeof sliceStatusValidator>>;

/** {@link Folded} */
export type Parked = Extract<SliceStatus, { kind: "parked" }>;
