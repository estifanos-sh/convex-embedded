import { v, type Infer } from "convex/values";
import type { Replayed } from "../../../../docs/spec/files/storage.yaml";

/** {@link Replayed} */
export const carriedValidator = () =>
  v.object({
    storageId: v.string(),
    sha256: v.string(),
    size: v.number(),
  });
export type Carried = Infer<ReturnType<typeof carriedValidator>>;
