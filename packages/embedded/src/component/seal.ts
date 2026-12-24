import { v, type Infer } from "convex/values";

import type { Named } from "../../../../docs/spec/fields/sealed.yaml";

/** {@link Named} */
export const sealValidator = () =>
  v.union(
    v.literal("plain"),
    v.literal("sealed"),
    v.object({ table: v.string(), row: v.string() }),
  );
export type Seal = Infer<ReturnType<typeof sealValidator>>;
