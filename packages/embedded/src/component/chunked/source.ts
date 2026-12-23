import type { Value } from "convex/values";

import type { Doc } from "../server";
import type { Stood } from "../stamp";
import type { HeldVerdicts, Bare } from "../sequenced/answers";
import type { Admitted, Entry, Logged, Marks } from "./log";
import type { Framed } from "./patched";
import type { Address } from "../../sequence/chunk/fold";
import type { Snap } from "./snapshot";
import type { Owned } from "./fold";
import type { Version } from "./version";
import type { Kind } from "../../sequence/schema";
import type { Born, Hold, Reseeded, Snapshot } from "../../../../../docs/spec/fields/log.yaml";
import type { Cut, Versioned } from "../../../../../docs/spec/fields/merge.yaml";
import type { Patch } from "../../../../../docs/spec/mutations/revisions.yaml";
import type { Ranged } from "../../../../../docs/spec/runtime/limits/transactions.yaml";

export interface Place {
  readonly field: string;
  readonly table: string;
  readonly rowId: string;
  readonly name: string;
}

/** {@link Snapshot} */
export interface Stored {
  readonly value: Value;
  readonly digest: string;
  readonly entry?: Version;
  readonly bytes: number;
}

/** {@link Hold} */
export interface Row extends Stored {
  readonly gone?: true;
  readonly entries?: Value;
  readonly rest: number;
  readonly present: boolean;
  readonly room?: string;
  readonly framed: Framed;
}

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
  readonly writer: Snap;
  readonly at: bigint;
  /** docs/spec/sync/reset.md, Pushed */
  readonly stood: Stood;
}

/** {@link Cut} */
export type Start =
  | { readonly kind: "unstarted" }
  | { readonly kind: "snapshot" }
  | { readonly kind: "step"; readonly record: number };

export interface Holds {
  readonly place: Place;
  readonly kind: Kind;
  readonly own: Owned;
  readonly start: Start;
  readonly named?: { writer: string; index: number; version: Version };
  readonly read: Value;
  /** {@link Hold} */
  readonly digest: string;
  readonly viewed?: number;
  /** {@link Hold} */
  readonly leaves?: string;
  readonly logged: number;
}

/** {@link Versioned} */
export interface Entered {
  readonly table: string;
  readonly rowId: string;
  readonly name: string;
  readonly value?: Value;
  readonly version: Version;
  readonly present: boolean;
  readonly kind: Kind;
}

/** {@link Hold} */
export type Marked = Omit<Marks, "trusted" | "forget"> & { readonly forget: readonly string[] };

/** {@link Ranged} */
export interface Booked extends Admitted<Logged> {
  file(): Promise<void>;
  close(): Promise<void>;
}

export interface Kept {
  readonly counter: number;
  readonly held?: HeldVerdicts;
  readonly bare?: readonly (readonly Bare[])[];
}

/** {@link Hold} */
export interface Source {
  readonly now: bigint;
  /** {@link Hold} */
  check(asking: Ask): Promise<Checked>;
  /** {@link Born} */
  stored(field: string): Stored;
  /** {@link Reseeded} */
  gone(field: string): boolean;
  /** {@link Hold} */
  bodies(
    field: string,
    incs: number[],
    version: Version,
    address?: Address,
  ): Promise<Doc<"chunkBodies">[] | null>;
  /** {@link Patch} */
  kept(
    field: string,
    version: Version,
    seed: string | undefined,
  ): Promise<Uint8Array[] | undefined>;
  /** {@link Hold} */
  hold(
    fields: readonly Holds[],
    keep: { bytes: number; documents: number },
  ): Promise<{ held: ReadonlySet<string>; entered: readonly Entered[] }>;
  /** {@link Hold} */
  mark(marks: Marked, verdicts: readonly Kept[], admitted: Booked): Promise<void>;
  /** {@link Hold} */
  log(writer: string, rows: Entry["rows"]): Promise<void>;
  refuse(error: unknown): Promise<Error | undefined>;
  kind(table: string, name: string): Kind | undefined;
}
