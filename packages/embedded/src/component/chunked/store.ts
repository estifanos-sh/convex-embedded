/**
 * What the chunked field reads and writes, one method an access: each read names the one index
 * range Convex records for it (a `first()` records only up to the key it yields), so the counted
 * model the bench runs this code over (`bench/walker/component.ts`) records the same read set.
 * A query's store reads on its own snapshot, a stale one when the caller asked
 * (`useStaleSnapshot`); a mutation's reads enter its read set.
 */
import type { DocumentByName, WithoutSystemFields } from "convex/server";
import type { CommitTsPlaceholder } from "convex/values";

import type { DataModel, Doc, Id, MutationCtx } from "../server";
import { ConvexReads } from "./reads";
import type { Cursor } from "./version";

export type Chunked =
  | "chunkHeads"
  | "chunkBodies"
  | "chunkMaps"
  | "chunkNames"
  | "chunkRows"
  | "chunkMarkers"
  | "chunkHosted"
  | "chunkApplied"
  | "admissions";

export type Fields<T extends Chunked> = WithoutSystemFields<Document<T>>;
export type Document<T extends Chunked> = DocumentByName<DataModel, T>;
/** Convex's `PatchValue`, which it does not export. */
export type Patch<T extends Chunked> = {
  [P in keyof Document<T>]?: undefined extends Document<T>[P]
    ? Document<T>[P] | undefined
    : Document<T>[P];
};

export interface Reads {
  /** The snapshot this store reads at. */
  readonly snapshot: bigint;
  head(field: string): Promise<Doc<"chunkHeads"> | null>;
  body(field: string, inc: number): Promise<Doc<"chunkBodies"> | null>;
  map(field: string, inc: number): Promise<Doc<"chunkMaps"> | null>;
  name(field: string, writer: string): Promise<Doc<"chunkNames"> | null>;
  /** Every chunk of the field after the head's, by incarnation. */
  bodies(field: string): Promise<Doc<"chunkBodies">[]>;
  /** Every re-key map of the field. */
  maps(field: string): Promise<Doc<"chunkMaps">[]>;
  /** The field's writer dictionary. */
  names(field: string): Promise<Doc<"chunkNames">[]>;
  /** The rows past `cursor` at or below `upto`, in cursor order, at most `limit`. */
  rows(field: string, cursor: Cursor, upto: bigint, limit: number): Promise<Doc<"chunkRows">[]>;
  /** The field's first row past `cursor`, its oldest unfolded row when `cursor` is the control's:
   * every row at or before it is deleted, and a range from the cursor reads none of their index
   * tombstones, which Convex keeps through its index retention window. */
  oldest(field: string, cursor: Cursor): Promise<Doc<"chunkRows"> | null>;
  /** A writer's unfolded rows of the field, in cursor order, which is its counter order. */
  own(field: string, writer: string): Promise<Doc<"chunkRows">[]>;
  /** The writer's first unfolded row of the field, its status entry. */
  status(field: string, writer: string): Promise<Doc<"chunkRows"> | null>;
  /** The writer's newest unfolded row of the field. */
  newest(field: string, writer: string): Promise<Doc<"chunkRows"> | null>;
  /** The writer's `S` past the field's control as its last call's log kept it. */
  applied(field: string, writer: string): Promise<Doc<"chunkApplied"> | null>;
  /** Every writer's kept `S` of the field. */
  states(field: string): Promise<Doc<"chunkApplied">[]>;
  row(id: Id<"chunkRows">): Promise<Doc<"chunkRows"> | null>;
  markers(writer: string): Promise<Doc<"chunkMarkers">[]>;
  marker(id: Id<"chunkMarkers">): Promise<Doc<"chunkMarkers"> | null>;
  hosted(field: string): Promise<Doc<"chunkHosted"> | null>;
  /** The first field of `table` past `after` with an unfolded hosted row (build4.md §7). */
  hostedField(table: string, after: string | undefined): Promise<string | undefined>;
  admission(writer: string): Promise<Doc<"admissions"> | null>;
}

export interface Writes {
  insert<T extends Chunked>(table: T, value: Fields<T>): Promise<Id<T>>;
  patch<T extends Chunked>(table: T, id: Id<T>, value: Patch<T>): Promise<void>;
  delete<T extends Chunked>(table: T, id: Id<T>): Promise<void>;
  /** The transaction's commit timestamp, written where a document names its own commit. */
  readonly commit: CommitTsPlaceholder;
  /** 64 random bits, hex, a fold's own (build5.md §2.1). */
  nonce(): string;
}

export type Store = Reads & Writes;

/** {@link Store} over a Convex mutation's `ctx.db`. */
export class ConvexStore extends ConvexReads implements Store {
  constructor(private readonly writer: MutationCtx) {
    super(writer);
  }

  get commit(): CommitTsPlaceholder {
    return this.writer.db.vars.commitTs;
  }

  insert<T extends Chunked>(table: T, value: Fields<T>): Promise<Id<T>> {
    return this.writer.db.insert(table, value);
  }

  patch<T extends Chunked>(table: T, id: Id<T>, value: Patch<T>): Promise<void> {
    return this.writer.db.patch(table, id, value);
  }

  delete<T extends Chunked>(table: T, id: Id<T>): Promise<void> {
    return this.writer.db.delete(table, id);
  }

  nonce(): string {
    const bytes = new Uint8Array(8);
    crypto.getRandomValues(bytes);
    let out = "";
    for (const byte of bytes) out += byte.toString(16).padStart(2, "0");
    return out;
  }
}

/** Bytes as a document stores them. */
export const stored = (bytes: Uint8Array): ArrayBuffer => new Uint8Array(bytes).buffer;
