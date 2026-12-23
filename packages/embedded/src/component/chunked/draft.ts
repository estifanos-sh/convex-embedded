import type { CommitTsPlaceholder, Value } from "convex/values";

import { IndexKey } from "../../server/key";
import { commitTsPlaceholder } from "../../lib/commit";
import { DocumentSize } from "../../lib/size";
import { LIMITS } from "../../lib/limits";
import type { Usage } from "../../lib/limit";
import { EmbeddedInvariantError } from "../../lib/error";
import type { Doc, Id, QueryCtx } from "../server";
import { Meter } from "../meter";
import { ConvexReads } from "./reads";
import {
  type Chunked,
  ConvexStore,
  type Document,
  type Fields,
  type Patch,
  type Store,
  sameAddress,
} from "./store";
import type { Address } from "../../sequence/chunk/fold";
import type { Cursor } from "./version";
import type { Hold } from "../../../../../docs/spec/fields/log.yaml";

interface Written {
  readonly table: Chunked;
  readonly doc: Record<string, unknown> | null;
}

export type Drafted =
  | { readonly kind: "insert"; readonly table: Chunked; readonly id: string; readonly doc: Value }
  | {
      readonly kind: "patch";
      readonly table: Chunked;
      readonly id: string;
      readonly set: Value;
      readonly unset: string[];
    }
  | { readonly kind: "delete"; readonly table: Chunked; readonly id: string };

export interface Flip {
  readonly writer: string;
  readonly counter: number;
  readonly code: string;
}

type Change =
  | { kind: "insert"; table: Chunked }
  | { kind: "patch"; table: Chunked; set: Record<string, unknown>; unset: Set<string> }
  | { kind: "delete"; table: Chunked };

/** {@link Hold} */
export class Draft extends ConvexReads implements Store {
  readonly #written = new Map<string, Written>();
  readonly #changes = new Map<string, Change>();
  readonly #flips: Flip[] = [];
  #minted = 0;
  /** docs/spec/runtime/limits/transactions.yaml, Ranged */
  readonly #charged = new Map<string, number>();
  #bytes = 0;

  constructor(ctx: QueryCtx, rowIds?: ReadonlyMap<string, string>, spent?: Partial<Usage>) {
    super(ctx, rowIds, spent);
  }

  get written(): { documents: number; bytes: number } {
    return { documents: this.#charged.size, bytes: this.#bytes };
  }

  get commit(): CommitTsPlaceholder {
    return commitTsPlaceholder;
  }

  nonce(): string {
    return ConvexStore.nonce();
  }

  flip(writer: string, counter: number, code: string): Promise<void> {
    this.#flips.push({ writer, counter, code });
    return Promise.resolve();
  }

  get flips(): readonly Flip[] {
    return this.#flips;
  }

  get writes(): Drafted[] {
    const out: Drafted[] = [];
    for (const [id, change] of this.#changes) {
      const doc = this.#written.get(id)?.doc;
      switch (change.kind) {
        case "insert": {
          if (doc === null || doc === undefined) break;
          const { _id: _, _creationTime: __, ...fields } = doc;
          out.push({ kind: "insert", table: change.table, id, doc: Draft.#value(fields) });
          break;
        }
        case "patch":
          out.push({
            kind: "patch",
            table: change.table,
            id,
            set: Draft.#value(change.set),
            unset: [...change.unset],
          });
          break;
        case "delete":
          out.push({ kind: "delete", table: change.table, id });
          break;
      }
    }
    return out;
  }

  insert<T extends Chunked>(table: T, value: Fields<T>): Promise<Id<T>> {
    const id = `draft${this.#minted++}`;
    if (!Draft.#id(table, id)) throw new EmbeddedInvariantError("chunked: a draft id refused");
    this.#changes.set(id, { kind: "insert", table });
    this.#put(table, id, { ...value, _id: id, _creationTime: 0 });
    return Promise.resolve(id);
  }

  async patch<T extends Chunked>(table: T, id: Id<T>, value: Patch<T>): Promise<void> {
    const held = await this.#get(table, id);
    const doc: Record<string, unknown> = { ...held };
    const change = this.#changes.get(id) ?? {
      kind: "patch" as const,
      table,
      set: {},
      unset: new Set<string>(),
    };
    for (const [key, field] of Object.entries(value)) {
      if (field === undefined) delete doc[key];
      else doc[key] = field;
      if (change.kind !== "patch") continue;
      if (field === undefined) {
        delete change.set[key];
        change.unset.add(key);
      } else {
        change.set[key] = field;
        change.unset.delete(key);
      }
    }
    this.#changes.set(id, change);
    this.#put(table, id, doc);
  }

  delete<T extends Chunked>(table: T, id: Id<T>): Promise<void> {
    this.#written.set(id, { table, doc: null });
    const minted = this.#changes.get(id)?.kind === "insert";
    this.#charge(id, minted ? undefined : 0);
    if (minted) this.#changes.delete(id);
    else this.#changes.set(id, { kind: "delete", table });
    return Promise.resolve();
  }

  static #value(this: void, fields: Record<string, unknown>): Value {
    const out: Record<string, Value> = {};
    for (const [key, field] of Object.entries(fields)) {
      const value = Draft.#decode(field);
      if (value !== undefined) out[key] = value;
    }
    return out;
  }

  static #decode(this: void, field: unknown): Value | undefined {
    if (field === null || typeof field === "string" || typeof field === "number") return field;
    if (field === commitTsPlaceholder) return commitTsPlaceholder;
    if (typeof field === "boolean" || typeof field === "bigint") return field;
    if (field instanceof ArrayBuffer) return field;
    if (Array.isArray(field)) {
      const items: Value[] = [];
      for (const item of field) {
        const value = Draft.#decode(item);
        if (value === undefined)
          throw new EmbeddedInvariantError("chunked: a draft wrote no value");
        items.push(value);
      }
      return items;
    }
    if (typeof field === "object") {
      const out: Record<string, Value> = {};
      for (const [key, item] of Object.entries(field)) {
        const value = Draft.#decode(item);
        if (value !== undefined) out[key] = value;
      }
      return out;
    }
    return undefined;
  }

  #put(table: Chunked, id: string, doc: Record<string, unknown>): void {
    this.#written.set(id, { table, doc });
    const minted = this.#changes.get(id)?.kind === "insert";
    this.#charge(
      id,
      DocumentSize.measure(minted ? { ...doc, _id: undefined } : doc, LIMITS.longestId),
    );
  }

  /** docs/spec/runtime/limits/transactions.yaml, Ranged */
  #charge(id: string, bytes: number | undefined): void {
    this.#bytes += (bytes ?? 0) - (this.#charged.get(id) ?? 0);
    if (bytes === undefined) this.#charged.delete(id);
    else this.#charged.set(id, bytes);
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

  #folded(field: string, found: readonly Doc<"chunkFolds">[], after: number): Doc<"chunkFolds">[] {
    return this.#over(
      "chunkFolds",
      found,
      (doc) => doc.field === field && doc.counter > after,
      (doc) => [doc.field, doc.counter],
    );
  }

  #one<T extends Chunked>(
    table: T,
    found: Document<T> | null,
    kept: (doc: Document<T>) => boolean,
    order: (doc: Document<T>) => readonly unknown[],
  ): Document<T> | null {
    return this.#over(table, found === null ? [] : [found], kept, order)[0] ?? null;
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
    return this.#one(
      "chunkHeads",
      found,
      (doc) => doc.field === field,
      (doc) => [doc.field],
    );
  }

  override async parts(
    field: string,
    incs: readonly number[],
    address?: Address,
  ): Promise<Doc<"chunkBodies">[][]> {
    const found = await super.parts(field, incs, address);
    return incs.map((inc, at) =>
      this.#over(
        "chunkBodies",
        found[at] ?? [],
        (doc) => doc.field === field && sameAddress(doc.address, address) && doc.inc === inc,
        (doc) => [doc.field, doc.address, doc.inc, doc.part],
      ),
    );
  }

  override async map(
    field: string,
    inc: number,
    address?: Address,
  ): Promise<Doc<"chunkMaps"> | null> {
    const found = await super.map(field, inc, address);
    return this.#one(
      "chunkMaps",
      found,
      (doc) => doc.field === field && sameAddress(doc.address, address) && doc.inc === inc,
      (doc) => [doc.field, doc.address, doc.inc],
    );
  }

  override async name(field: string, writer: string): Promise<Doc<"chunkNames"> | null> {
    const found = await super.name(field, writer);
    return this.#one(
      "chunkNames",
      found,
      (doc) => doc.field === field && doc.writer === writer,
      (doc) => [doc.field, doc.writer],
    );
  }

  override async named(field: string, index: number): Promise<Doc<"chunkNames"> | null> {
    const found = await super.named(field, index);
    return this.#one(
      "chunkNames",
      found,
      (doc) => doc.field === field && doc.index === index,
      (doc) => [doc.field, doc.index],
    );
  }

  override async bodies(field: string): Promise<Doc<"chunkBodies">[]> {
    return this.#over(
      "chunkBodies",
      await super.bodies(field),
      (doc) => doc.field === field && (doc.inc > 0 || doc.address !== undefined),
      (doc) => [doc.field, doc.address, doc.inc, doc.part],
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
    return this.#one(
      "chunkRows",
      found,
      (doc) => doc._id === id,
      () => [],
    );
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
    return this.#one(
      "chunkMarkers",
      found,
      (doc) => doc._id === id,
      () => [],
    );
  }

  override async hosted(field: string): Promise<Doc<"chunkHosted"> | null> {
    const found = await super.hosted(field);
    return this.#one(
      "chunkHosted",
      found,
      (doc) => doc.field === field,
      (doc) => [doc.field],
    );
  }

  override async admission(writer: string): Promise<Doc<"admissions"> | null> {
    const found = await super.admission(writer);
    return this.#one(
      "admissions",
      found,
      (doc) => doc.writer === writer,
      (doc) => [doc.writer],
    );
  }

  override async folds(field: string, after: number): Promise<Doc<"chunkFolds">[]> {
    return this.#folded(field, await super.folds(field, after), after);
  }

  override kept(field: string, from: number): AsyncIterable<Doc<"chunkFolds">> {
    return this.#merged(
      "chunkFolds",
      super.kept(field, from),
      (doc) => doc.field === field && doc.counter >= from,
      (doc) => [doc.field, doc.counter],
    );
  }

  override retiring(field: string, least: number | undefined): AsyncIterable<Doc<"chunkMaps">> {
    return this.#merged(
      "chunkMaps",
      super.retiring(field, least),
      (doc) => doc.field === field && doc.address === undefined && doc.inc >= (least ?? doc.inc),
      (doc) => [doc.field, doc.address, doc.inc],
    );
  }

  /** docs/spec/runtime/limits/transactions.yaml, Ranged */
  override get held(): Partial<Usage> {
    return Meter.plus(super.held, {
      documentsWritten: this.#charged.size,
      bytesWritten: this.#bytes,
    });
  }

  async *#merged<T extends Chunked>(
    table: T,
    found: AsyncIterable<Document<T>>,
    kept: (doc: Document<T>) => boolean,
    order: (doc: Document<T>) => readonly unknown[],
  ): AsyncIterable<Document<T>> {
    const key = (doc: Document<T>) => IndexKey.encode([...order(doc), doc._id]);
    const drafted = this.#over(table, [], kept, order);
    let at = 0;
    for await (const doc of found) {
      const stored = key(doc);
      while (at < drafted.length) {
        const next = drafted[at];
        if (next === undefined || IndexKey.compare(key(next), stored) >= 0) break;
        yield next;
        at += 1;
      }
      if (!this.#written.has(doc._id)) yield doc;
    }
    yield* drafted.slice(at);
  }
}
