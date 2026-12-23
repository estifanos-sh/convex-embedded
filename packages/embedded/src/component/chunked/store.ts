/** {@link Slice} */
import type { DocumentByName, WithoutSystemFields } from "convex/server";
import type { CommitTsPlaceholder } from "convex/values";

import type { DataModel, Doc, Id, MutationCtx } from "../server";
import { Amends } from "../sequenced/amends";
import { Receipts } from "../sequenced/receipts";
import type { Admitted } from "./log";
import { ConvexReads } from "./reads";
import type { Address } from "../../sequence/chunk/fold";
import type { Usage } from "../../lib/limit";
import type { Cursor } from "./version";
import type {
  Flipped,
  Hold,
  Parted,
  Slice,
  Cursor as CursorLaw,
} from "../../../../../docs/spec/fields/log.yaml";

export type Chunked =
  | "chunkHeads"
  | "chunkBodies"
  | "chunkMaps"
  | "chunkNames"
  | "chunkRows"
  | "chunkMarkers"
  | "chunkHosted"
  | "chunkFolds"
  | "admissions";

export type Fields<T extends Chunked> = WithoutSystemFields<Document<T>>;
export type Document<T extends Chunked> = DocumentByName<DataModel, T>;
export type Patch<T extends Chunked> = {
  [P in keyof Document<T>]?: undefined extends Document<T>[P]
    ? Document<T>[P] | undefined
    : Document<T>[P];
};

export interface Reads {
  readonly snapshot: bigint;
  head(field: string): Promise<Doc<"chunkHeads"> | null>;
  /** {@link Parted} */
  parts(field: string, incs: readonly number[], address?: Address): Promise<Doc<"chunkBodies">[][]>;
  map(field: string, inc: number, address?: Address): Promise<Doc<"chunkMaps"> | null>;
  name(field: string, writer: string): Promise<Doc<"chunkNames"> | null>;
  named(field: string, index: number): Promise<Doc<"chunkNames"> | null>;
  bodies(field: string): Promise<Doc<"chunkBodies">[]>;
  maps(field: string, since: number): Promise<Doc<"chunkMaps">[]>;
  names(field: string): Promise<Doc<"chunkNames">[]>;
  rows(field: string, cursor: Cursor, upto: bigint, limit: number): Promise<Doc<"chunkRows">[]>;
  /** {@link CursorLaw} */
  oldest(field: string, cursor: Cursor): Promise<Doc<"chunkRows"> | null>;
  own(field: string, writer: string): Promise<Doc<"chunkRows">[]>;
  status(field: string, writer: string): Promise<Doc<"chunkRows"> | null>;
  newest(field: string, writer: string): Promise<Doc<"chunkRows"> | null>;
  row(id: Id<"chunkRows">): Promise<Doc<"chunkRows"> | null>;
  markers(writer: string): Promise<Doc<"chunkMarkers">[]>;
  marker(id: Id<"chunkMarkers">): Promise<Doc<"chunkMarkers"> | null>;
  hosted(field: string): Promise<Doc<"chunkHosted"> | null>;
  admission(writer: string): Promise<Doc<"admissions"> | null>;
  /** docs/spec/sync/reset.md, Ids */
  floor(): Promise<number>;
}

export interface Writes {
  insert<T extends Chunked>(table: T, value: Fields<T>): Promise<Id<T>>;
  patch<T extends Chunked>(table: T, id: Id<T>, value: Patch<T>): Promise<void>;
  delete<T extends Chunked>(table: T, id: Id<T>): Promise<void>;
  readonly commit: CommitTsPlaceholder;
  nonce(): string;
}

export interface Store extends Reads, Writes {
  folds(field: string, after: number): Promise<Doc<"chunkFolds">[]>;
  /** {@link Floor} */
  kept(field: string, from: number): AsyncIterable<Doc<"chunkFolds">>;
  /** {@link Floor} */
  retiring(field: string, least: number | undefined): AsyncIterable<Doc<"chunkMaps">>;
  /** docs/spec/runtime/limits/transactions.yaml, Ranged */
  room(owed: Partial<Usage>): Promise<number>;
  /** {@link Hold} */
  narrowed(table: string, rowId: string): Promise<boolean>;
  /** {@link Flipped} */
  flip(writer: string, counter: number, code: string): Promise<void>;
}

/** docs/spec/fields/log.yaml, Hold */
export interface Receipted {
  receipts(writer: string): Promise<Receipts>;
}

export class ConvexStore extends ConvexReads implements Store, Admitted<Doc<"admissions">> {
  constructor(
    private readonly writer: MutationCtx,
    rowIds?: ReadonlyMap<string, string>,
    spent?: Partial<Usage>,
  ) {
    super(writer, rowIds, spent);
    this.#amends = new Amends(writer.db);
  }

  readonly #amends: Amends;

  /** docs/spec/fields/log.yaml, Hold */
  override head(field: string): Promise<Doc<"chunkHeads"> | null> {
    return this.writer.db
      .query("chunkHeads")
      .withIndex("by_field", (q) => q.eq("field", field))
      .first();
  }

  admitted(writer: string): Promise<Doc<"admissions"> | null> {
    return this.admission(writer);
  }

  async owe(
    writer: string,
    row: Doc<"admissions"> | null,
    held: Patch<"admissions">,
  ): Promise<void> {
    if (row === null)
      await this.insert("admissions", {
        writer,
        clock: 0,
        readyThrough: 0,
        collection: "idle",
        ...held,
      });
    else await this.patch("admissions", row._id, held);
  }

  get commit(): CommitTsPlaceholder {
    return this.writer.db.vars.commitTs;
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
    return ConvexStore.nonce();
  }

  /** docs/spec/mutations/admission.yaml, Resend */
  async receipts(writer: string): Promise<Receipts> {
    return (await Receipts.open(this.writer.db, writer)).receipts;
  }

  async flip(writer: string, counter: number, code: string): Promise<void> {
    await this.#amends.file({ writer, counter, kind: "flipped", code });
  }

  static nonce(this: void): string {
    const bytes = new Uint8Array(8);
    crypto.getRandomValues(bytes);
    let out = "";
    for (const byte of bytes) out += byte.toString(16).padStart(2, "0");
    return out;
  }
}

export const stored = (bytes: Uint8Array): ArrayBuffer => new Uint8Array(bytes).buffer;

/** docs/spec/fields/kinds.yaml, Composed */
export const housed = (address: Address): Address | undefined =>
  address.some((key) => key.startsWith("$")) ? address : undefined;

/** docs/spec/fields/kinds.yaml, Composed */
export const sameAddress = (held: Address | undefined, address: Address | undefined): boolean =>
  held === undefined || address === undefined
    ? held === address
    : held.length === address.length && held.every((key, at) => key === address[at]);
