import { v, type Infer } from "convex/values";

/**
 * A file a replay carries as one its device's run stored, as the upload its replica bound it to
 * reserved it: its digest, lowercase hex, and size.
 */
export const carriedValidator = () =>
  v.object({
    storageId: v.string(),
    sha256: v.string(),
    size: v.number(),
  });
export type Carried = Infer<ReturnType<typeof carriedValidator>>;
