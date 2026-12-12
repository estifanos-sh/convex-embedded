/** {@link Applied} */
import { type Infer, v } from "convex/values";

import { versionValidator } from "./version";
import type { Applied } from "../../../../../docs/spec/fields/log.yaml";

export const movedValidator = () =>
  v.object({
    address: v.array(v.string()),
    holding: v.union(v.literal("chunk"), v.literal("ids"), v.literal("slots")),
    inc: v.number(),
    bytes: v.bytes(),
  });
export type Moved = Infer<ReturnType<typeof movedValidator>>;

export const keptValidator = () =>
  v.object({
    version: versionValidator(),
    seed: v.string(),
    bytes: v.number(),
    docs: v.array(movedValidator()),
  });
export type Kept = Infer<ReturnType<typeof keptValidator>>;
