import type { FunctionArgs } from "convex/server";
import type { GenericId } from "convex/values";

import type { Doc } from "../server";
import type { Version } from "./version";
import type { Refused } from "../sequenced/answers";
import type { Kind } from "../../sequence/schema";
import type { Usage } from "../../lib/limit";
import type { EmbeddedComponent } from "../../server/define";
import type { Ask, Checked, Holds, Place, Seated, Stored, TrialArgs } from "../../server/folds";
import type { Wake } from "../../server/settles";
import type { Behind, Hold, Snapshot, Woken } from "../../../../../docs/spec/fields/log.yaml";
import type { Seated as SeatedLaw } from "../../../../../docs/spec/mutations/nested.yaml";
import type { Patch } from "../../../../../docs/spec/mutations/revisions.yaml";
import type { Viewed } from "../../../../../docs/spec/runtime/limits/transactions.yaml";

/** {@link Behind}, {@link Hold} */
export interface Source {
  readonly now: bigint;
  /** {@link Behind} */
  check(asking: Ask, stale?: boolean, rows?: readonly (Stored | undefined)[]): Promise<Checked>;
  /** {@link Viewed} */
  check(
    asking: Ask,
    stale: boolean,
    rows: readonly (Stored | undefined)[] | undefined,
    reserve: Partial<Usage>,
  ): Promise<Checked | undefined>;
  /** {@link Behind} */
  bodies(field: string, incs: number[], version: Version): Promise<Doc<"chunkBodies">[] | null>;
  /** {@link Patch} */
  kept(
    field: string,
    version: Version,
    seed: string | undefined,
  ): Promise<Uint8Array[] | undefined>;
  /** {@link Snapshot} */
  stored(places: readonly Place[]): Promise<Stored[] | undefined>;
  /** {@link Hold} */
  hold(
    fields: readonly Holds[],
    marks: FunctionArgs<EmbeddedComponent["chunks"]["hold"]>["marks"],
    keep: { bytes: number; documents: number },
  ): Promise<{ held: ReadonlySet<string>; marked: boolean }>;
  /** {@link Hold} */
  log(args: FunctionArgs<EmbeddedComponent["chunks"]["log"]>): Promise<void>;
  /** {@link Hold} */
  trial(fields: readonly Holds[]): Promise<TrialArgs | undefined>;
  /** {@link Hold} */
  try(args: TrialArgs): Promise<{ held: boolean; refused?: Refused }>;
  /** {@link SeatedLaw} */
  unseat(place: Place, seat: Seated): Promise<void>;
  /** {@link Woken} */
  wake(wakes: readonly Wake[]): Promise<GenericId<"_scheduled_functions"> | undefined>;
  refuse(error: unknown): Promise<Error | undefined>;
  kind(table: string, name: string): Kind | undefined;
}
