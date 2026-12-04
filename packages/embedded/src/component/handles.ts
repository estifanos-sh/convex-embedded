import { v, type Infer } from "convex/values";

import type { Folded, Minted } from "../../../../docs/spec/sync/reset.md";

/**
 * The application's mutations a reset schedules, as the function handles `createFunctionHandle`
 * gave it: `remint`, its step minting the rows again ({@link Minted}); `run`, the settle of a
 * row's collaborative fields, which a slice waiting on a field's fold schedules ({@link Folded}).
 */
export const handlesValidator = () => v.object({ remint: v.string(), run: v.string() });

export type Handles = Infer<ReturnType<typeof handlesValidator>>;
