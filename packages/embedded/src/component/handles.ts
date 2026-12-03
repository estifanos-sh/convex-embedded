import { v, type Infer } from "convex/values";

import type { Folded, Minted } from "../../../../docs/spec/sync/reset.md";

/**
 * The application's mutations a reset schedules, as the function handles `createFunctionHandle`
 * gave it: `remint`, its step minting the rows again ({@link Minted}); `run` and `settle`, the
 * settle of a field the sequenced log holds and of a row's fields held as chunks, which a slice
 * waiting on a field's fold schedules ({@link Folded}).
 */
export const handlesValidator = () =>
  v.object({ remint: v.string(), run: v.string(), settle: v.string() });

export type Handles = Infer<ReturnType<typeof handlesValidator>>;
