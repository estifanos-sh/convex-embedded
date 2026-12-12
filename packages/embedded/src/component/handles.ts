import { v, type Infer } from "convex/values";

import type { Folded, Minted } from "../../../../docs/spec/sync/reset.md";

/** {@link Minted}, {@link Folded} */
export const handlesValidator = () => v.object({ remint: v.string(), run: v.string() });

export type Handles = Infer<ReturnType<typeof handlesValidator>>;
