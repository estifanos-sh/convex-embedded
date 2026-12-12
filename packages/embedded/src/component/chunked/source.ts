import type { Value } from "convex/values";

import type { Doc } from "../server";
import type { HeldVerdicts, Bare } from "../sequenced/answers";
import type { Entry } from "./log";
import type { Framed } from "./patched";
import type { Snap } from "./snapshot";
import type { Owned } from "./fold";
import type { Version } from "./version";
import type { Kind } from "../../sequence/schema";
import type { Behind, Born, Hold, Snapshot } from "../../../../../docs/spec/fields/log.yaml";
import type { Versioned } from "../../../../../docs/spec/fields/merge.yaml";
import type { Patch } from "../../../../../docs/spec/mutations/revisions.yaml";

/** A held field by its row. */
export interface Place {
  readonly field: string;
  readonly table: string;
  readonly rowId: string;
  readonly name: string;
}

/** A held field's row as the push's run read it: its value of the field, its version entry, and
 * its size as Convex measures a read of it ({@link Snapshot}). */
export interface Stored {
  readonly value: Value;
  /** `value`'s digest, hashed once where the run read it. */
  readonly digest: string;
  readonly entry?: Version;
  readonly bytes: number;
}

/** A held field's row as the push's hold patches it ({@link Hold}): the row's version entries,
 * its bytes past the field, whether it holds the field, the room it is in and how it stands
 * before the patch. */
export interface Row extends Stored {
  /** The row is gone, so its fields' records stay logged. */
  readonly gone?: true;
  readonly entries?: Value;
  readonly rest: number;
  readonly present: boolean;
  readonly room?: string;
  readonly framed: Framed;
}

/** What a push's check asks: its writer, and each field it reads, the fields of a row together. */
export interface Ask {
  readonly writer: string;
  readonly whole: boolean;
  readonly fields: readonly (Place & {
    readonly ops: readonly ArrayBuffer[];
    readonly unstarted?: true;
  })[];
}

export interface Checked {
  readonly fields: readonly (Stored & { readonly snap: Snap })[];
  /** The writer's documents, read once a call, which each field's `snap` stands beside
   * (`Snapshot.join`). */
  readonly writer: Snap;
  readonly at: bigint;
  /** The state's stamp on the snapshot (`Stamp.version`). */
  readonly stamp: string;
}

/** A field a hold folds: its place and kind, the call's own rows of it, and what the call read. */
export interface Holds {
  readonly place: Place;
  readonly kind: Kind;
  readonly own: Owned;
  readonly unstarted?: true;
  readonly named?: { writer: string; index: number; version: Version };
  readonly read: Value;
  /** {@link Hold} */
  readonly digest: string;
  readonly viewed?: number;
  /** {@link Hold} */
  readonly leaves?: string;
  readonly logged: number;
}

/** {@link Versioned}: a fold's answer the run writes into its row, its version entry and, where
 * the fold shows it, its value; or the fresh entry of a field the hold left with ordered ops. */
export interface Entered {
  readonly table: string;
  readonly rowId: string;
  readonly name: string;
  readonly value?: Value;
  readonly version: Version;
  /** The row held a value of the field, so a shown empty value is written. */
  readonly present: boolean;
  readonly kind: Kind;
}

/** {@link Hold}: what a push's log writes, the markers it forgets as its device names them. */
export type Logs = Omit<Entry, "trusted" | "forget"> & { readonly forget: readonly string[] };

/** What each record's receipt keeps of the call. */
export interface Kept {
  readonly counter: number;
  readonly held?: HeldVerdicts;
  readonly bare?: readonly (readonly Bare[])[];
}

/** {@link Behind}, {@link Hold}: what a push's chunked fields read and write. */
export interface Source {
  readonly now: bigint;
  /** {@link Behind}: `S` of every field `asking` names, on one stale snapshot, beside each row as
   * the push's run read it. */
  check(asking: Ask): Promise<Checked>;
  /** {@link Born}: a field's row as the run read it before the first record naming it ran. */
  stored(field: string): Stored;
  /** {@link Behind} */
  bodies(field: string, incs: number[], version: Version): Promise<Doc<"chunkBodies">[] | null>;
  /** {@link Patch} */
  kept(
    field: string,
    version: Version,
    seed: string | undefined,
  ): Promise<Uint8Array[] | undefined>;
  /** {@link Hold}: the fields it folded, and each fold the run writes into its row. */
  hold(
    fields: readonly Holds[],
    keep: { bytes: number; documents: number },
  ): Promise<{ held: ReadonlySet<string>; entered: readonly Entered[] }>;
  /** {@link Hold} */
  log(logs: Logs, verdicts: readonly Kept[]): Promise<void>;
  refuse(error: unknown): Promise<Error | undefined>;
  kind(table: string, name: string): Kind | undefined;
}
