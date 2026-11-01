import type {
  GenericDataModel,
  GenericDatabaseReader,
  GenericDocument,
  GenericMutationCtx,
  GenericQueryCtx,
  GenericTableInfo,
  OrderedQuery,
  PaginationOptions,
  PaginationResult,
} from "convex/server";
import type { Value as ConvexValue } from "convex/values";

import { Filter } from "../client/filter";
import { Value } from "../client/value";
import { errorMessage, hostedError, inadmissible } from "../lib/error";
import { LIMITS } from "../lib/limits";
import { SearchBuilder } from "../runtime/context/expression";
import { fieldValue } from "../schema/field";
import { Expression } from "./expression";
import type { Installation } from "./installation";
import { SearchCopy } from "./search";
import { Terms } from "./terms";
import type { Split } from "../../../../docs/spec/queries/pagination.yaml";
import type { Counts } from "../../../../docs/spec/search/hosted.yaml";

type Ctx = Pick<GenericQueryCtx<GenericDataModel>, "db" | "runQuery" | "meta">;
/** A `withSearchIndex` filter as the application writes it. */
export type SearchFilterOf = Parameters<
  ReturnType<GenericDatabaseReader<GenericDataModel>["query"]>["withSearchIndex"]
>[1];

/** What a `withSearchIndex` filter asks: the text it searches, and the fields it holds equal. */
interface Asked {
  query: string;
  filters: readonly { field: string; value: ConvexValue | undefined }[];
}

/** The rows a search reads and how it reads them: Convex's own reads in a query, stale in a mutation. */
export interface Reader {
  known(table: string, id: string): Promise<GenericDocument | null>;
  /** A mutation's stale reads; a query has none. */
  readonly stale?: GenericMutationCtx<GenericDataModel>["runQuery"];
}

/** A hit's version, as a search over the versions ranks it. */
type Hit = GenericDocument;

/**
 * A search over a searched collaborative text, read through its versions ({@link Counts}): Convex's search over `embeddedSearch_<table>` ranks the versions, and a hit counts when
 * it is its row's newest version (`sequencer:selected`) and its row stands with the
 * filters the search holds. Rows answer in Convex's order: score, then the newer row. A version is
 * created no earlier than its row, and Convex streams equal scores newest version first, so once
 * the stream reaches a version created at `c`, every kept hit of that score whose row is newer
 * than `c` is final; the search reads past its answer only that far, under Convex's own bounds.
 *
 * In a query the reads are Convex's. A mutation's search reads the versions and their marks on a
 * stale view, so no settlement it never sees conflicts with it, and reads each kept hit's row and
 * version as its own transaction does: a real change to either conflicts, as in Convex.
 */
export class Versioned implements OrderedQuery<GenericTableInfo> {
  readonly #predicates: ((row: GenericDocument) => boolean)[] = [];
  readonly #asked: Asked;
  readonly #terms: Terms;

  constructor(
    private readonly ctx: Ctx,
    private readonly installation: Installation,
    private readonly reader: Reader,
    private readonly table: string,
    private readonly index: string,
    private readonly field: string,
    private readonly built: SearchFilterOf,
  ) {
    this.#asked = Versioned.#decode(built, field);
    this.#terms = new Terms(this.#asked.query);
  }

  /** The same search afresh, with none of this one's filters: a search reads once. */
  again(): Versioned {
    return new Versioned(
      this.ctx,
      this.installation,
      this.reader,
      this.table,
      this.index,
      this.field,
      this.built,
    );
  }

  get key(): unknown {
    const { query, filters } = this.#asked;
    return {
      query,
      filters: filters.map(({ field, value }) => [field, value ?? { $undefined: null }]),
    };
  }

  /** The table holding the versions of `table`'s searched texts. */
  get #versions(): string {
    return SearchCopy.table(this.table);
  }

  filter(predicate: Parameters<OrderedQuery<GenericTableInfo>["filter"]>[0]): this {
    const expression = Expression.decode(Filter.serialize(predicate));
    this.#predicates.push((row) => {
      try {
        return expression.passes(row);
      } catch (error) {
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", errorMessage(error));
      }
    });
    return this;
  }

  /**
   * A page over the versions ({@link Split}). Equal scores are ordered by their rows within the
   * page.
   */
  async paginate(options: PaginationOptions): Promise<PaginationResult<GenericDocument>> {
    const read = await this.#page(options.cursor, options.numItems);
    const kept = await this.#keep(read.page);
    const order = new Ordering();
    for (const [at, hit] of read.page.entries()) order.read(this.#key(hit), hit, kept[at] ?? null);
    return { page: order.end(), isDone: read.isDone, continueCursor: read.continueCursor };
  }

  async collect(): Promise<GenericDocument[]> {
    const rows = [];
    for await (const row of this.#rows(1)) rows.push(row);
    return rows;
  }

  async take(n: number): Promise<GenericDocument[]> {
    const rows: GenericDocument[] = [];
    if (n <= 0) return rows;
    for await (const row of this.#rows(n, n)) {
      rows.push(row);
      if (rows.length >= n) break;
    }
    return rows;
  }

  async first(): Promise<GenericDocument | null> {
    return (await this.take(1))[0] ?? null;
  }

  async unique(): Promise<GenericDocument | null> {
    const [first, second] = await this.take(2);
    if (first !== undefined && second !== undefined)
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `unique() query returned more than one result from table ${this.table}:
 [${Versioned.#id(first._id)}, ${Versioned.#id(second._id)}, ...]`,
      );
    return first ?? null;
  }

  [Symbol.asyncIterator](): AsyncIterator<GenericDocument> {
    return this.#rows(1)[Symbol.asyncIterator]();
  }

  /**
   * The rows in Convex's order, each once it is final. Each read of the versions asks what the
   * answer still lacks, `asked` rows when the caller says how many it takes, else twice the last
   * read, as the device's search reads its chunks.
   */
  async *#rows(start: number, asked?: number): AsyncGenerator<GenericDocument> {
    const order = new Ordering();
    const pull = this.#stream();
    let done = false;
    let pulled = 0;
    let given = 0;
    let size = start;
    while (!done) {
      const want = asked === undefined ? size : Math.max(1, asked - given);
      // Convex ranks at most 1,024 versions: one needed only to order rows already held crosses
      // that bound, and one the caller asks for meets Convex's own refusal.
      if (pulled >= LIMITS.searchResults && asked !== undefined && asked <= LIMITS.searchResults)
        throw inadmissible("limitExceeded");
      const read = await pull(want);
      done = read.isDone;
      pulled += read.page.length;
      const kept = await this.#keep(read.page);
      for (const [at, hit] of read.page.entries())
        order.read(this.#key(hit), hit, kept[at] ?? null);
      for (const row of done ? order.end() : order.take()) {
        given += 1;
        yield row;
      }
      size *= 2;
    }
  }

  /**
   * The ranked versions, `n` more at a time: in a query one Convex search read lazily, as a query
   * runs one paginated read and no more; in a mutation pages of a stale view.
   */
  #stream(): (n: number) => Promise<{ page: Hit[]; isDone: boolean }> {
    if (this.reader.stale !== undefined) {
      let cursor: string | null = null;
      return async (n) => {
        const read = await this.#page(cursor, n);
        cursor = read.continueCursor;
        return read;
      };
    }
    const iterator = this.#search()[Symbol.asyncIterator]();
    return async (n) => {
      const page: Hit[] = [];
      while (page.length < n) {
        const next = await iterator.next();
        if (next.done === true) return { page, isDone: true };
        page.push(next.value);
      }
      return { page, isDone: false };
    };
  }

  /**
   * Convex's search of the versions, by the application's own filter: the versions' table declares
   * the index again under its name, search field and filter fields.
   */
  #search(): OrderedQuery<GenericTableInfo> {
    const db: GenericDatabaseReader<GenericDataModel> = this.ctx.db;
    return db.query(this.#versions).withSearchIndex(this.index, this.built);
  }

  /** One page of the ranked versions: Convex's own read in a query, a stale view's in a mutation. */
  async #page(cursor: string | null, numItems: number): Promise<PaginationResult<Hit>> {
    const stale = this.reader.stale;
    if (stale === undefined) return await this.#search().paginate({ cursor, numItems });
    const read = await stale(
      SearchCopy.HITS,
      {
        table: this.table,
        index: this.index,
        field: this.field,
        query: this.#asked.query,
        filters: this.#asked.filters,
        cursor,
        numItems,
      },
      { useStaleSnapshot: true },
    );
    this.#fresh(read.snap);
    return read;
  }

  /**
   * Each hit's row when the hit counts (rule R), else `null`: the hits' marks read in one call,
   * then each selected hit's row, which must stand with the filters the search holds and pass the
   * query's own filters.
   */
  async #keep(hits: readonly Hit[]): Promise<(GenericDocument | null)[]> {
    if (hits.length === 0) return [];
    const { component } = this.installation;
    const asked = {
      hits: hits.map((hit) => ({
        table: this.table,
        rowId: Versioned.#id(hit.row),
        field: this.field,
        ts: Versioned.#ts(hit),
      })),
    };
    const stale = this.reader.stale;
    const marks =
      stale === undefined
        ? await this.ctx.runQuery(component.sequencer.selected, asked)
        : await stale(component.sequencer.selected, asked, { useStaleSnapshot: true });
    if (stale !== undefined) this.#fresh(marks.snap);
    const kept: (GenericDocument | null)[] = [];
    for (const [at, hit] of hits.entries()) {
      if (marks.selected[at] !== true) {
        kept.push(null);
        continue;
      }
      const row = await this.reader.known(this.table, Versioned.#id(hit.row));
      if (stale !== undefined) {
        const version = this.ctx.db.normalizeId(this.#versions, Versioned.#id(hit._id));
        if (version === null || (await this.ctx.db.get(this.#versions, version)) === null) {
          kept.push(null);
          continue;
        }
      }
      const holds =
        row !== null &&
        this.#asked.filters.every(({ field, value }) =>
          Value.equal(fieldValue(row, field), value),
        ) &&
        this.#predicates.every((test) => test(row));
      kept.push(holds ? row : null);
    }
    return kept;
  }

  #key(hit: Hit): string {
    const text = hit[this.field];
    return this.#terms.key(typeof text === "string" ? text : "");
  }

  /** A stale view older than the transaction's could miss a version its search must find. */
  #fresh(snap: bigint): void {
    if (snap < this.ctx.meta.getSnapshotTs())
      throw hostedError(
        "EMBEDDED_SNAPSHOT_STALE",
        `search: a mutation's view at ${snap} is older than its transaction's`,
      );
  }

  static #id(this: void, id: unknown): string {
    if (typeof id !== "string")
      throw hostedError("EMBEDDED_INVARIANT", "search: a version names no row");
    return id;
  }

  static #ts(this: void, hit: Hit): bigint {
    const ts = hit.ts;
    if (typeof ts !== "bigint")
      throw hostedError("EMBEDDED_INVARIANT", "search: a version holds no commit timestamp");
    return ts;
  }

  /** The search a `withSearchIndex` filter asks, as Convex's builder records it. */
  static #decode(this: void, filter: SearchFilterOf, field: string): Asked {
    const built: unknown = Reflect.apply(filter, undefined, [new SearchBuilder()]);
    if (!(built instanceof SearchBuilder))
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "A search filter must be built from its `q`.");
    let query: string | undefined;
    const filters: { field: string; value: ConvexValue | undefined }[] = [];
    for (const step of built.export()) {
      if (typeof step.fieldPath !== "string")
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          "A search filter names its field by a string.",
        );
      if (step.type === "Search") {
        if (step.fieldPath !== field || typeof step.value !== "string")
          throw hostedError(
            "EMBEDDED_INVALID_ARGUMENT",
            `A search of ${field} searches it for a string.`,
          );
        query = step.value;
      } else
        filters.push({
          field: step.fieldPath,
          value: step.value === undefined ? undefined : Value.convex(Value.convexJson(step.value)),
        });
    }
    if (query === undefined)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "A search filter must search its field.");
    return { query, filters };
  }
}

/**
 * Hits in Convex's order as they stream: runs of equal score (equal `Terms` keys) in stream order,
 * each run's rows newest first. A run's row is final once its run ends, or once the stream reaches
 * a version created before the row: every version still to come of that score is older. A hit that
 * does not count (a superseded or unsettled version, a deleted row's) answers no row and ends no
 * run: Convex streams it among its score's versions by its own creation, which a run of rows, held
 * in row order, would otherwise be cut at.
 */
class Ordering {
  #key: string | undefined;
  #members: GenericDocument[] = [];
  readonly ready: GenericDocument[] = [];

  read(key: string, hit: Hit, row: GenericDocument | null): void {
    if (row !== null) {
      if (key !== this.#key) this.#close();
      this.#key = key;
      this.#members.push(row);
    }
    this.#members.sort((left, right) => Ordering.#created(right) - Ordering.#created(left));
    const created = Ordering.#created(hit);
    while (this.#members[0] !== undefined && Ordering.#created(this.#members[0]) > created)
      this.ready.push(...this.#members.splice(0, 1));
  }

  /** The rows final so far, taken. */
  take(): GenericDocument[] {
    return this.ready.splice(0);
  }

  /** Every row, the stream having ended. */
  end(): GenericDocument[] {
    this.#close();
    return this.take();
  }

  #close(): void {
    this.ready.push(...this.#members.splice(0));
  }

  static #created(this: void, doc: GenericDocument): number {
    const created = doc._creationTime;
    return typeof created === "number" ? created : 0;
  }
}
