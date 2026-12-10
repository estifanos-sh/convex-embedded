/**
 * What the chunked field reads and writes, one method an access: each read names the one index
 * range Convex records for it (a `first()` records only up to the key it yields).
 * A query's store reads on its own snapshot, a stale one when the caller asked
 * (`useStaleSnapshot`); a mutation's reads enter its read set.
 */
import type { DocumentByName, WithoutSystemFields } from "convex/server";
import type { CommitTsPlaceholder } from "convex/values";

import { internal } from "../_generated/api";
import type { DataModel, Doc, Id, MutationCtx } from "../server";
import { Controls } from "../sequenced/controls";
import { ConvexReads } from "./reads";
import type { Cursor } from "./version";
import type { Front } from "../../../../../docs/spec/fields/conflicts.yaml";
import type { Hold, Parted } from "../../../../../docs/spec/fields/log.yaml";

export type Chunked =
  | "chunkHeads"
  | "chunkBodies"
  | "chunkMaps"
  | "chunkNames"
  | "chunkRows"
  | "chunkMarkers"
  | "chunkHosted"
  | "chunkAdoptions"
  | "chunkFolds"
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
  /** Each of documents `incs`' parts in order, none for one unstored ({@link Parted}); number 0
   * holds the control's state past its first part. */
  parts(field: string, incs: readonly number[]): Promise<Doc<"chunkBodies">[][]>;
  map(field: string, inc: number): Promise<Doc<"chunkMaps"> | null>;
  name(field: string, writer: string): Promise<Doc<"chunkNames"> | null>;
  /** The writer the field's dictionary gives index `index`. */
  named(field: string, index: number): Promise<Doc<"chunkNames"> | null>;
  /** Every part of every document of the field's containers, by number, the control's state's
   * at number 0 left out. */
  bodies(field: string): Promise<Doc<"chunkBodies">[]>;
  /** The field's re-key maps its folds wrote past control counter `since`. */
  maps(field: string, since: number): Promise<Doc<"chunkMaps">[]>;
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
  /** The writer's newest unfolded row of the field, which holds the `S` its call's log kept. */
  newest(field: string, writer: string): Promise<Doc<"chunkRows"> | null>;
  row(id: Id<"chunkRows">): Promise<Doc<"chunkRows"> | null>;
  markers(writer: string): Promise<Doc<"chunkMarkers">[]>;
  marker(id: Id<"chunkMarkers">): Promise<Doc<"chunkMarkers"> | null>;
  hosted(field: string): Promise<Doc<"chunkHosted"> | null>;
  /** The field's logged adoptions, by index (docs/spec/fields/log.yaml, Adopted). */
  adoptions(field: string): Promise<Doc<"chunkAdoptions">[]>;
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

export interface Store extends Reads, Writes {
  folds(field: string, after: number): Promise<Doc<"chunkFolds">[]>;
  /** {@link Floor} */
  kept(field: string): AsyncIterable<Doc<"chunkFolds">>;
  /** {@link Front}: the writers registered under partition key `identity` at or below the
   * snapshot. Their rows are inserted once and never changed, and a later one commits past the
   * snapshot, outside the range read, so the read meets no concurrent push. */
  members(identity: string): Promise<Doc<"ancestry">[]>;
  /** {@link Front}: the greatest low each of `writers` stated, 0 for none, read on a stale
   * snapshot outside the read set: a stale low is never above the one its row holds now. */
  lows(writers: readonly string[]): Promise<number[]>;
  /** The first dictionary index a writer may take: past the one the latest reset minted the rows'
   * items again under (docs/spec/sync/reset.md, Ids), 0 before any. */
  floor(): Promise<number>;
  /** {@link Hold}: whether the settle of `table`'s row `rowId` narrows a failed fold or failed
   * whole, so no hold folds its own rows past the row's log until a fold of the row passes. */
  narrowed(table: string, rowId: string): Promise<boolean>;
}

/** {@link Store} over a Convex mutation's `ctx.db`; `rowIds` as `ConvexReads` takes it. */
export class ConvexStore extends ConvexReads implements Store {
  readonly #narrowed = new Map<string, boolean>();
  readonly #members = new Map<string, Doc<"ancestry">[]>();
  readonly #lows = new Map<string, number>();

  constructor(
    private readonly writer: MutationCtx,
    rowIds?: ReadonlyMap<string, string>,
  ) {
    super(writer, rowIds);
  }

  /** A mutation reads a field's control alone: its row's range would put every control of the row
   * in the transaction's read set, and a fold of a sibling field, which patches only its own
   * control and may leave the row unwritten, would then conflict with it (docs/spec/fields/log.yaml,
   * Hold). */
  override head(field: string): Promise<Doc<"chunkHeads"> | null> {
    return this.writer.db
      .query("chunkHeads")
      .withIndex("by_field", (q) => q.eq("field", field))
      .first();
  }

  get commit(): CommitTsPlaceholder {
    return this.writer.db.vars.commitTs;
  }

  async members(identity: string): Promise<Doc<"ancestry">[]> {
    const known = this.#members.get(identity);
    if (known !== undefined) return known;
    const members = await this.writer.db
      .query("ancestry")
      .withIndex("by_identity", (q) => q.eq("identity", identity).lte("ts", this.snapshot))
      .collect();
    this.#members.set(identity, members);
    return members;
  }

  /** {@link Front} */
  async lows(writers: readonly string[]): Promise<number[]> {
    const unread = [...new Set(writers.filter((writer) => !this.#lows.has(writer)))];
    if (unread.length > 0) {
      const read = await this.writer.runQuery(
        internal.chunks.lows,
        { writers: unread },
        { useStaleSnapshot: true },
      );
      for (const [at, writer] of unread.entries()) this.#lows.set(writer, read[at] ?? 0);
    }
    return writers.map((writer) => this.#lows.get(writer) ?? 0);
  }

  async floor(): Promise<number> {
    const minted = await this.writer.db.query("minted").first();
    return minted === null ? 0 : minted.index + 1;
  }

  /** Read once a row while the store stands: only a settle's link writes the control's narrowing
   * and failure, never a fold, so a hold of the row's many fields reads one range for them all, the
   * one `Meter.NARROWED` holds back for a row. */
  async narrowed(table: string, rowId: string): Promise<boolean> {
    const key = `${table}\u0000${rowId}`;
    const known = this.#narrowed.get(key);
    if (known !== undefined) return known;
    const control = await this.writer.db
      .query("rowControls")
      .withIndex("by_row", (q) => q.eq("table", table).eq("rowId", rowId))
      .first();
    const narrowed = Controls.narrowed(control);
    this.#narrowed.set(key, narrowed);
    return narrowed;
  }

  insert<T extends Chunked>(table: T, value: Fields<T>): Promise<Id<T>> {
    const field: unknown = Reflect.get(value, "field");
    const writer: unknown = Reflect.get(value, "writer");
    this.wrote(
      table,
      typeof field === "string" ? field : undefined,
      typeof writer === "string" ? writer : "",
    );
    return this.writer.db.insert(table, value);
  }

  patch<T extends Chunked>(table: T, id: Id<T>, value: Patch<T>): Promise<void> {
    this.wrote(table, undefined, "", id);
    return this.writer.db.patch(table, id, value);
  }

  delete<T extends Chunked>(table: T, id: Id<T>): Promise<void> {
    this.wrote(table, undefined, "", id);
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
