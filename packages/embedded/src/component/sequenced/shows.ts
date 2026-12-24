import { type Infer, v } from "convex/values";

import type { Adopted, Seeded } from "../../../../../docs/spec/fields/log.yaml";

/** {@link Adopted}, {@link Seeded} */
export const showsValidator = () => v.union(v.string(), v.object({ seed: v.string() }));
export type Shows = Infer<ReturnType<typeof showsValidator>>;
