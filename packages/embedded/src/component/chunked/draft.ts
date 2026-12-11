import { CommitTsPlaceholder } from "convex/values";

import { IndexKey } from "../../server/key";
import { DocumentSize } from "../../lib/size";
import { LIMITS } from "../../lib/limits";
import { EmbeddedInvariantError } from "../../lib/error";
import type { Doc, Id, QueryCtx } from "../server";
import { ConvexReads } from "./reads";
import {
  type Chunked,
  ConvexStore,
  type Document,
  type Fields,
  type Patch,
  type Store,
} from "./store";
import type { Cursor } from "./version";
import type { Hold } from "../../../../../docs/spec/fields/log.yaml";

interface Written {
  readonly table: Chunked;
  readonly doc: Record<string, unknown> | null;
}

/** {@link Hold} */
export class Draft extends ConvexReads implements Store {
  readonly #written = new Map<string, Written>();
  readonly #commit = new CommitTsPlaceholder();
  #minted = 0;
  #documents = 0;
  #bytes = 0;

  constructor(ctx: QueryCtx, rowIds?: ReadonlyMap<string, string>) {
    super(ctx, rowIds);
  }

  get written(): { documents: number; bytes: number } {
    return { documents: this.#documents, bytes: this.#bytes };
  }

  get commit(): CommitTsPlaceholder {
    return this.#commit;
  }

  nonce(): string {
    return ConvexStore.nonce();
  }

  insert<T extends Chunked>(table: T, value: Fields<T>): Promise<Id<T>> {
    const id = `draft${this.#minted++}`;
    if (!Draft.#id(table, id)) throw new EmbeddedInvariantError("chunked: a draft id refused");
    this.#put(table, id, { ...value, _id: id, _creationTime: 0 });
    return Promise.resolve(id);
  }

  async patch<T extends Chunked>(table: T, id: Id<T>, value: Patch<T>): Promise<void> {
    const held = await this.#get(table, id);
    const doc: Record<string, unknown> = { ...held };
    for (const [key, field] of Object.entries(value))
      if (field === undefined) delete doc[key];
      else doc[key] = field;
    this.#put(table, id, doc);
  }

  delete<T extends Chunked>(table: T, id: Id<T>): Promise<void> {
    this.#written.set(id, { table, doc: null });
    this.#documents += 1;
    return Promise.resolve();
  }

  #put(table: Chunked, id: string, doc: Record<string, unknown>): void {
    this.#written.set(id, { table, doc });
    this.#documents += 1;
    this.#bytes += DocumentSize.measure(doc, LIMITS.longestId);
  }

  async #get<T extends Chunked>(table: T, id: Id<T>): Promise<Record<string, unknown> | null> {
    const written = this.#written.get(id);
    if (written !== undefined) return written.doc;
    return await this.ctx.db.get(table, id);
  }

  #over<T extends Chunked>(
    table: T,
    found: readonly Document<T>[],
    kept: (doc: Document<T>) => boolean,
    order: (doc: Document<T>) => readonly unknown[],
    descending = false,
  ): Document<T>[] {
    const out = found.filter((doc) => !this.#written.has(doc._id));
    for (const written of this.#written.values())
      if (written.table === table && written.doc !== null && Draft.#document(table, written.doc))
        if (kept(written.doc)) out.push(written.doc);
    const keyed = out.map((doc) => ({ doc, key: IndexKey.encode([...order(doc), doc._id]) }));
    keyed.sort((a, b) => IndexKey.compare(a.key, b.key) * (descending ? -1 : 1));
    return keyed.map(({ doc }) => doc);
  }

  #touched(table: Chunked): number {
    let count = 0;
    for (const written of this.#written.values()) if (written.table === table) count += 1;
    return count;
  }

  static #document<T extends Chunked>(
    this: void,
    _table: T,
    _doc: Record<string, unknown>,
  ): _doc is Document<T> {
    return true;
  }

  static #id<T extends Chunked>(this: void, _table: T, _id: string): _id is Id<T> {
    return true;
  }

  static #after(this: void, a: unknown, b: unknown): number {
    return IndexKey.compare(IndexKey.encode([a]), IndexKey.encode([b]));
  }

  override async head(field: string): Promise<Doc<"chunkHeads"> | null> {
    const found = await super.head(field);
    const [head] = this.#over(
      "chunkHeads",
      found === null ? [] : [found],
      (doc) => doc.field === field,
      (doc) => [doc.field],
    );
    return head ?? null;
  }

  override async parts(field: string, incs: readonly number[]): Promise<Doc<"chunkBodies">[][]> {
    const found = await super.parts(field, incs);
    return incs.map((inc, at) =>
      this.#over(
        "chunkBodies",
        found[at] ?? [],
        (doc) => doc.field === field && doc.inc === inc,
        (doc) => [doc.field, doc.inc, doc.part],
      ),
    );
  }

  override async map(field: string, inc: number): Promise<Doc<"chunkMaps"> | null> {
    const found = await super.map(field, inc);
    const [map] = this.#over(
      "chunkMaps",
      found === null ? [] : [found],
      (doc) => doc.field === field && doc.inc === inc,
      (doc) => [doc.field, doc.inc],
    );
    return map ?? null;
  }

  override async name(field: string, writer: string): Promise<Doc<"chunkNames"> | null> {
    const found = await super.name(field, writer);
    const [name] = this.#over(
      "chunkNames",
      found === null ? [] : [found],
      (doc) => doc.field === field && doc.writer === writer,
      (doc) => [doc.field, doc.writer],
    );
    return name ?? null;
  }

  override async named(field: string, index: number): Promise<Doc<"chunkNames"> | null> {
    const found = await super.named(field, index);
    const [name] = this.#over(
      "chunkNames",
      found === null ? [] : [found],
      (doc) => doc.field === field && doc.index === index,
      (doc) => [doc.field, doc.index],
    );
    return name ?? null;
  }

  override async bodies(field: string): Promise<Doc<"chunkBodies">[]> {
    return this.#over(
      "chunkBodies",
      await super.bodies(field),
      (doc) => doc.field === field && doc.inc > 0,
      (doc) => [doc.field, doc.inc, doc.part],
    );
  }

  override async maps(field: string, since: number): Promise<Doc<"chunkMaps">[]> {
    return this.#over(
      "chunkMaps",
      await super.maps(field, since),
      (doc) => doc.field === field && doc.version > since,
      (doc) => [doc.field, doc.version],
    );
  }

  override async names(field: string): Promise<Doc<"chunkNames">[]> {
    return this.#over(
      "chunkNames",
      await super.names(field),
      (doc) => doc.field === field,
      (doc) => [doc.field, doc.writer],
    );
  }

  override async rows(
    field: string,
    cursor: Cursor,
    upto: bigint,
    limit: number,
  ): Promise<Doc<"chunkRows">[]> {
    const found = await super.rows(field, cursor, upto, limit + this.#touched("chunkRows"));
    return this.#over(
      "chunkRows",
      found,
      (doc) =>
        doc.field === field &&
        Draft.#after(doc.ts, cursor.ts) >= 0 &&
        Draft.#after(doc.ts, upto) <= 0 &&
        (Draft.#after(doc.ts, cursor.ts) > 0 || doc.seq > cursor.seq),
      (doc) => [doc.field, doc.ts, doc.seq],
    ).slice(0, limit);
  }

  override async oldest(field: string, cursor: Cursor): Promise<Doc<"chunkRows"> | null> {
    const [row] = await this.rows(field, cursor, 2n ** 63n - 1n, 1);
    return row ?? null;
  }

  override async own(field: string, writer: string): Promise<Doc<"chunkRows">[]> {
    return this.#over(
      "chunkRows",
      await super.own(field, writer),
      (doc) => doc.field === field && doc.writer === writer,
      (doc) => [doc.field, doc.writer, doc.ts, doc.seq],
    );
  }

  override async status(field: string, writer: string): Promise<Doc<"chunkRows"> | null> {
    return (await this.own(field, writer))[0] ?? null;
  }

  override async newest(field: string, writer: string): Promise<Doc<"chunkRows"> | null> {
    return (await this.own(field, writer)).at(-1) ?? null;
  }

  override async row(id: Id<"chunkRows">): Promise<Doc<"chunkRows"> | null> {
    const found = await super.row(id);
    const [row] = this.#over(
      "chunkRows",
      found === null ? [] : [found],
      (doc) => doc._id === id,
      () => [],
    );
    return row ?? null;
  }

  override async markers(writer: string): Promise<Doc<"chunkMarkers">[]> {
    return this.#over(
      "chunkMarkers",
      await super.markers(writer),
      (doc) => doc.writer === writer,
      (doc) => [doc.writer],
    );
  }

  override async marker(id: Id<"chunkMarkers">): Promise<Doc<"chunkMarkers"> | null> {
    const found = await super.marker(id);
    const [marker] = this.#over(
      "chunkMarkers",
      found === null ? [] : [found],
      (doc) => doc._id === id,
      () => [],
    );
    return marker ?? null;
  }

  override async hosted(field: string): Promise<Doc<"chunkHosted"> | null> {
    const found = await super.hosted(field);
    const [hosted] = this.#over(
      "chunkHosted",
      found === null ? [] : [found],
      (doc) => doc.field === field,
      (doc) => [doc.field],
    );
    return hosted ?? null;
  }

  override async adoptions(field: string): Promise<Doc<"chunkAdoptions">[]> {
    return this.#over(
      "chunkAdoptions",
      await super.adoptions(field),
      (doc) => doc.field === field,
      (doc) => [doc.field, doc.index],
    );
  }

  override async admission(writer: string): Promise<Doc<"admissions"> | null> {
    const found = await super.admission(writer);
    const [admission] = this.#over(
      "admissions",
      found === null ? [] : [found],
      (doc) => doc.writer === writer,
      (doc) => [doc.writer],
    );
    return admission ?? null;
  }

  override async folds(field: string, after: number): Promise<Doc<"chunkFolds">[]> {
    return this.#over(
      "chunkFolds",
      await super.folds(field, after),
      (doc) => doc.field === field && doc.counter > after,
      (doc) => [doc.field, doc.counter, doc.part],
    );
  }

  override async *kept(field: string): AsyncIterable<Doc<"chunkFolds">> {
    yield* await this.folds(field, Number.NEGATIVE_INFINITY);
  }
}
