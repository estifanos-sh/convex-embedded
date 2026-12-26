/** {@link Slice} */
import type { DocumentByName, WithoutSystemFields } from "convex/server";
import type { CommitTsPlaceholder } from "convex/values";

import type { DataModel, Doc, Id, MutationCtx } from "../server";
import { Receipts } from "../sequenced/receipts";
import { Pass } from "../pass";
import { ConvexReads, type Span } from "./reads";
import type { Address } from "../../sequence/chunk/fold";
import type { Usage } from "../../lib/limit";
import type { Parted, Slice } from "../../../../../docs/spec/fields/log.yaml";
import type { Composed } from "../../../../../docs/spec/fields/kinds.yaml";

export type Chunked =
  | "chunkHeads"
  | "chunkBodies"
  | "chunkMaps"
  | "chunkNames"
  | "chunkHosted"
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
  /** {@link Composed} */
  ahead(field: string, runs: readonly (readonly Address[])[]): Promise<void>;
  name(field: string, writer: string): Promise<Doc<"chunkNames"> | null>;
  named(field: string, index: number): Promise<Doc<"chunkNames"> | null>;
  maps(field: string, since: number): Promise<Doc<"chunkMaps">[]>;
  hosted(field: string): Promise<Doc<"chunkHosted"> | null>;
}

export interface Writes {
  insert<T extends Chunked>(table: T, value: Fields<T>): Promise<Id<T>>;
  patch<T extends Chunked>(table: T, id: Id<T>, value: Patch<T>): Promise<void>;
  delete<T extends Chunked>(table: T, id: Id<T>): Promise<void>;
  readonly commit: CommitTsPlaceholder;
  nonce(): string;
}

export interface Store extends Reads, Writes {
  /** {@link Floor} */
  retiring(field: string, least: number | undefined): AsyncIterable<Doc<"chunkMaps">>;
  /** docs/spec/runtime/limits/transactions.yaml, Ranged */
  room(owed: Partial<Usage>): Promise<number>;
  /** docs/spec/sync/reset.md, Ids */
  floor(): Promise<number>;
  /** {@link Composed} */
  free(field: string, generation: string | undefined, items?: readonly Address[]): Promise<void>;
}

/** docs/spec/fields/log.yaml, Hold */
export interface Receipted {
  receipts(writer: string): Promise<Receipts>;
}

export class ConvexStore extends ConvexReads implements Store {
  constructor(
    private readonly writer: MutationCtx,
    rowIds?: ReadonlyMap<string, string>,
  ) {
    super(writer, rowIds);
  }

  /** docs/spec/fields/log.yaml, Snapshot */
  protected override headed({ rowId }: Span, field: string): Span {
    return { rowId, first: field, last: field };
  }

  get commit(): CommitTsPlaceholder {
    return this.writer.db.vars.commitTs;
  }

  insert<T extends Chunked>(table: T, value: Fields<T>): Promise<Id<T>> {
    const field: unknown = Reflect.get(value, "field");
    const part: unknown =
      table === "chunkBodies"
        ? JSON.stringify(Reflect.get(value, "address"))
        : Reflect.get(value, "writer");
    this.wrote(
      table,
      typeof field === "string" ? field : undefined,
      typeof part === "string" ? part : "",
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

  async free(
    field: string,
    generation: string | undefined,
    items?: readonly Address[],
  ): Promise<void> {
    const head = await this.head(field);
    if (head === null) return;
    const work = {
      pass: "free" as const,
      field,
      head: head._id,
      ...(generation === undefined ? {} : { generation }),
      done: 0,
    };
    const pass = new Pass(this.writer);
    if (items === undefined) return await pass.start(work);
    for (const page of Pass.pages(items.map((item) => [...item])))
      await pass.start({ ...work, items: page });
  }

  nonce(): string {
    return ConvexStore.nonce();
  }

  /** docs/spec/mutations/admission.yaml, Resend */
  async receipts(writer: string): Promise<Receipts> {
    return (await Receipts.open(this.writer.db, writer)).receipts;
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
