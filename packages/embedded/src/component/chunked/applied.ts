/**
 * A writer's `S` past its field's control as its last call's log keeps it ({@link Applied}): the
 * documents its own unfolded rows moved, each as they left it, and the value's bytes then.
 */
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

/** The control's version and seed the state stands on, the value's bytes, and the documents. */
export const keptValidator = () =>
  v.object({
    version: versionValidator(),
    seed: v.string(),
    bytes: v.number(),
    docs: v.array(movedValidator()),
  });
export type Kept = Infer<ReturnType<typeof keptValidator>>;
