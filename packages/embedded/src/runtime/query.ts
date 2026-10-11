import type { Lease } from "./objects";
import { EmbeddedInvalidArgumentError, EmbeddedInvariantError } from "../lib/error";
import type {
  DocumentByName as Doc,
  FilterBuilder as ConvexFilterBuilder,
  GenericDataModel,
  IndexNames,
  IndexRange as ConvexIndexRange,
  IndexRangeBuilder as ConvexIndexRangeBuilder,
  NamedIndex,
  NamedSearchIndex,
  NamedTableInfo,
  PaginationOptions,
  PaginationResult,
  QueryInitializer,
  SearchFilter as ConvexSearchFilter,
  SearchFilterBuilder as ConvexSearchFilterBuilder,
  SearchIndexNames,
  TableNamesInDataModel,
} from "convex/server";
import type { JSONValue } from "convex/values";
import {
  DEFAULT_READ_PAGE,
  type Bound,
  type ColValue,
  type DocSurface,
  type IndexDef,
  PENDING_COMMIT_TS,
  type PlanRead,
  type PlanSpec,
  type StoredDoc,
  type TableDef,
} from "../storage/types";
import { base64url, unbase64url } from "../lib/base64";
import { sha256Text } from "../lib/sha";
import { fieldValue } from "../schema/field";
import type { Disclosure, Handed } from "../schema/disclosure";
import type { ReadAuthority } from "./cache";
import { Value } from "./value";
import { type End, type Interval, Intervals } from "./intervals";
import { column } from "./doc";
import { Filter } from "./filter";
import { Meter } from "./meter";
import { Scan } from "./scan";
import type { Ordered } from "../lib/ordered";
import { LIMITS } from "../lib/limits";

/** A row a mutation read, and each collaborative field of it as the read saw it. */
export interface BaseVersion {
  table: string;
  id: string;
  merge: Array<{ field: string; cursor?: bigint }>;
}

/** A scan's leading equality: only a row whose `field` holds `value` can match it. */
export interface ScanPoint {
  field: string;
  value: unknown;
}

export interface ReadTracker {
  doc?(table: string, id: string): void;
  table(table: string): void;
  scan?(table: string, match: (doc: StoredDoc) => boolean, point: ScanPoint): void;
  /** A read of the rows whose `fields` key on `index` lies inside `interval`. */
  range(
    table: string,
    index: string,
    fields: readonly string[],
    interval: Interval,
    match: (doc: StoredDoc) => boolean,
  ): void;
  point?(base: BaseVersion): void;
  /**
   * Marks a collaborative field the function writes: its group merges from the cut its context
   * names, so no read of it is a witness of the outcome.
   */
  written?(table: string, id: string, field: string): void;
  /** The end a watch pinned the paginated read `key` names at: Convex's query journal. */
  pinned?(key: string): string | undefined;
  /**
   * Where the page `page` (by `PageCursor.page`) pinned its end, which a page chained from its
   * provisional end starts at; `undefined` while it has pinned nothing.
   */
  anchor?(page: string): string | undefined;
  paged?(read: Paged): void;
  /** What holds the local URLs the run is handed, from the moment `getUrl` returns each. */
  readonly lease?: Lease;
  /**
   * The run read what the device holds of a file a held page names whose bytes have not landed
   * yet: a connected watch loads until they do, and the store answers it offline.
   */
  wait?(): void;
  /** The collaborative fields of `table` the evaluation read. */
  read?(table: string, fields: Iterable<string>): void;
  authority?: ReadAuthority;
}

/** One paginated read of an evaluation: the read it is, how it answered, and the order it walks. */
export interface Paged {
  /** The read's range and start cursor, which a watch pins its end under. */
  key: string;
  continueCursor: string;
  isDone: boolean;
  /** Whether it read to a fixed end: the caller's `endCursor`, or the one its watch pinned. */
  pinned: boolean;
  fields: readonly string[];
  signature: string;
}

/** One page's rows, whether its range ran out, the keys it ends and splits at, and its status. */
interface PageWalk {
  page: StoredDoc[];
  exhausted: boolean;
  last?: KeyTuple;
  middle?: KeyTuple;
  status: PaginationResult<unknown>["pageStatus"];
}

/** What a query reads its rows through: the store, or a system table's own rows. */
export interface QueryStore {
  readonly doc: Pick<DocSurface, "page" | "count" | "search" | "filter"> &
    Partial<Pick<DocSurface, "plan">> & {
      /**
       * The rows `ids` names, one answer for each id in its order, as the store reads them on the
       * calling thread or a system table answers them.
       */
      read(
        table: string,
        ids: readonly string[],
      ): readonly (StoredDoc | undefined)[] | Promise<readonly (StoredDoc | undefined)[]>;
    };
}

/** The rows a mutation staged over one table, as its queries read them. */
export interface QueryOverlay {
  readonly deleted: ReadonlySet<string>;
  readonly shadows: number;
  readonly empty: boolean;
  has(id: string): boolean;
  /** The ids of the stored rows a staged row or delete stands in for. */
  hidden(): string[];
  ordered(fields: readonly string[]): Ordered<StoredDoc>;
}

type TableInfo<DM extends GenericDataModel, T extends TableNamesInDataModel<DM>> = NamedTableInfo<
  DM,
  T
>;

type FilterPredicate<DM extends GenericDataModel, T extends TableNamesInDataModel<DM>> = Parameters<
  QueryInitializer<TableInfo<DM, T>>["filter"]
>[0];

type RangeType = "eq" | "gt" | "gte" | "lt" | "lte";

interface RangeExpression {
  type: RangeType;
  field: string;
  value: ColValue;
}

/** The receiver of a `withIndex` range callback: each bound narrows the next index field. */
class Range {
  private consumed = false;

  readonly eq = (field: string, value: ColValue): Range => this.next("eq", field, value);
  readonly gt = (field: string, value: ColValue): Range => this.next("gt", field, value);
  readonly gte = (field: string, value: ColValue): Range => this.next("gte", field, value);
  readonly lt = (field: string, value: ColValue): Range => this.next("lt", field, value);
  readonly lte = (field: string, value: ColValue): Range => this.next("lte", field, value);

  constructor(private readonly expressions: readonly RangeExpression[] = []) {}

  /** The store's bounds for `index`: equalities on its leading fields, then at most one range. */
  bounds(index: IndexDef): Bound[] | undefined {
    this.consume();
    const out: Bound[] = [];
    let at = 0;
    for (const field of index.fields) {
      const expression = this.expressions[at];
      if (!expression) break;
      if (expression.field !== field) {
        throw new EmbeddedInvalidArgumentError(
          `index range field ${expression.field} does not match index field ${field}`,
        );
      }
      if (expression.type === "eq") {
        out.push({ kind: "eq", value: expression.value });
        at++;
        continue;
      }
      const range: Bound = { kind: "range" };
      for (
        let current = this.expressions[at];
        current?.field === field;
        current = this.expressions[++at]
      ) {
        switch (current.type) {
          case "gt":
          case "gte":
            if (range.lowerInclusive !== undefined)
              throw new EmbeddedInvalidArgumentError(`duplicate lower bound on ${field}`);
            range.lower = current.value;
            range.lowerInclusive = current.type === "gte";
            break;
          case "lt":
          case "lte":
            if (range.upperInclusive !== undefined)
              throw new EmbeddedInvalidArgumentError(`duplicate upper bound on ${field}`);
            range.upper = current.value;
            range.upperInclusive = current.type === "lte";
            break;
          case "eq":
            throw new EmbeddedInvalidArgumentError(
              `equality bound follows range bound on ${field}`,
            );
        }
      }
      out.push(range);
      break;
    }
    const unused = this.expressions[at];
    if (unused !== undefined) {
      throw new EmbeddedInvalidArgumentError(
        `index range field ${unused.field} is not usable by ${index.name}`,
      );
    }
    return out.length ? out : undefined;
  }

  private next(type: RangeType, field: string, value: ColValue): Range {
    this.consume();
    return new Range([
      ...this.expressions,
      { type, field, value: column(value, "query bound value") },
    ]);
  }

  private consume(): void {
    if (this.consumed) {
      throw new EmbeddedInvalidArgumentError(
        "IndexRangeBuilder has already been used! Chain your method calls like `q => q.eq(...).eq(...)`. See https://docs.convex.dev/using/indexes",
      );
    }
    this.consumed = true;
  }
}

/** What a `withSearchIndex` callback names: the search field's query, then equality filters. */
interface SearchExpression {
  field: string;
  query: string;
  filters: Array<{ field: string; value: ColValue }>;
}

/**
 * The receiver of a `withSearchIndex` callback: `search` once, then `eq` on filter fields, as
 * Convex's search filter builder answers.
 */
class Search {
  private consumed = false;

  constructor(private readonly expression?: SearchExpression) {}

  readonly search = (field: string, query: string): Search => {
    if (this.expression !== undefined)
      throw new EmbeddedInvalidArgumentError("search can only be called once in a search filter");
    if (typeof query !== "string")
      throw new EmbeddedInvalidArgumentError("search query must be a string");
    return this.next({ field, query, filters: [] });
  };

  readonly eq = (field: string, value: unknown): Search => {
    const expression = this.expression;
    if (expression === undefined)
      throw new EmbeddedInvalidArgumentError("a search filter must call search before eq");
    return this.next({
      ...expression,
      filters: [...expression.filters, { field, value: column(value, "search filter value") }],
    });
  };

  /** The expression the chain built, checked against `index`. */
  read(table: string, index: IndexDef): SearchExpression {
    const [searchField, ...filterFields] = index.fields;
    this.consume();
    const expression = this.expression;
    if (expression === undefined)
      throw new EmbeddedInvalidArgumentError("a search filter must call search");
    if (expression.field !== searchField) {
      throw new EmbeddedInvalidArgumentError(
        `search field ${expression.field} is not the search field of ${table}.${index.name}`,
      );
    }
    if (expression.filters.length > LIMITS.searchFilters) {
      throw new EmbeddedInvalidArgumentError(
        `a search query takes at most ${LIMITS.searchFilters} filter expressions`,
      );
    }
    const unknown = expression.filters.find(({ field }) => !filterFields.includes(field));
    if (unknown !== undefined) {
      throw new EmbeddedInvalidArgumentError(
        `${unknown.field} is not a filter field of ${table}.${index.name}`,
      );
    }
    return expression;
  }

  private next(expression: SearchExpression): Search {
    this.consume();
    return new Search(expression);
  }

  private consume(): void {
    if (this.consumed) {
      throw new EmbeddedInvalidArgumentError(
        "SearchFilterBuilder has already been used! Chain your method calls like `q => q.search(...).eq(...)`.",
      );
    }
    this.consumed = true;
  }
}

/** The order key a search walks: its score, then creation time, then id, all descending. */
const SEARCH_ORDER = ["$score", "_creationTime", "_id"] as const;

type KeyTuple = readonly unknown[];

/** The index a read without `withIndex` walks: every row by creation time. */
const CREATION_INDEX = "by_creation_time";

/**
 * One table read as Convex's `QueryInitializer`, which `Reader.query` answers with: the source is
 * fixed first, then the chain narrows it, and one terminal call consumes it.
 */
export class Query<DM extends GenericDataModel, T extends TableNamesInDataModel<DM>> {
  private bounds: Bound[] | undefined;
  private indexName: string | undefined;
  private indexFields: string[] = [];
  /** Set by `paginate`, which tracks the window its page covers once it has read it. */
  private windowed = false;
  private consumed = false;
  private limitCount: number | undefined;
  private orderDir: "asc" | "desc" = "asc";
  private ordered = false;
  /** Each `.filter`'s expression, as convex-js serializes it. */
  private readonly filters: JSONValue[] = [];
  /** The top-level keys holding a collaborative field a filter reads. */
  private named: string[] | undefined;
  private searching: (SearchExpression & { index: string }) | undefined;
  /** Each result's score, as the search read it, by id. */
  private readonly scores = new Map<string, number>();

  constructor(
    private readonly store: QueryStore,
    private readonly def: TableDef,
    private readonly overlay: () => QueryOverlay | undefined,
    private readonly tracker?: ReadTracker,
    private readonly view: "replicated" | "device" = "replicated",
    private readonly disclosure?: Disclosure,
    private readonly meter?: Meter,
    private readonly initializer = true,
  ) {}

  fullTableScan(): Query<DM, T> {
    return this.source("fullTableScan");
  }

  withIndex<I extends IndexNames<TableInfo<DM, T>>>(
    index: I,
    range?: (
      q: ConvexIndexRangeBuilder<Doc<DM, T>, NamedIndex<TableInfo<DM, T>, I>>,
    ) => ConvexIndexRange,
  ): Query<DM, T> {
    const query = this.source("withIndex");
    const declared = this.def.indexes.find((i) => i.name === index);
    if (!declared)
      throw new EmbeddedInvalidArgumentError(
        `unknown index ${String(index)} on table ${this.def.name}`,
      );
    if (range) {
      // The callback is typed by Convex's own index-range builder; `Range` answers the same calls.
      const builder = range(
        new Range() as unknown as ConvexIndexRangeBuilder<
          Doc<DM, T>,
          NamedIndex<TableInfo<DM, T>, I>
        >,
      );
      if (!(builder instanceof Range)) {
        throw new EmbeddedInvalidArgumentError("Index range callback must return a range builder.");
      }
      query.bounds = builder.bounds(declared);
    }
    query.indexName = String(index);
    query.indexFields = declared.fields;
    return query;
  }

  withSearchIndex<I extends SearchIndexNames<TableInfo<DM, T>>>(
    index: I,
    filter: (
      q: ConvexSearchFilterBuilder<Doc<DM, T>, NamedSearchIndex<TableInfo<DM, T>, I>>,
    ) => ConvexSearchFilter,
  ): Query<DM, T> {
    const query = this.source("withSearchIndex");
    const declared = this.def.searchIndexes?.find((held) => held.name === index);
    if (!declared)
      throw new EmbeddedInvalidArgumentError(
        `unknown search index ${String(index)} on table ${this.def.name}`,
      );
    // The callback is typed by Convex's own search filter builder; `Search` answers the same calls.
    const built: unknown = filter(
      new Search() as unknown as ConvexSearchFilterBuilder<
        Doc<DM, T>,
        NamedSearchIndex<TableInfo<DM, T>, I>
      >,
    );
    if (!(built instanceof Search)) {
      throw new EmbeddedInvalidArgumentError(
        "Search filter callback must return a search builder.",
      );
    }
    query.searching = { ...built.read(this.def.name, declared), index: declared.name };
    query.orderDir = "desc";
    query.ordered = true;
    return query;
  }

  order(dir: "asc" | "desc"): Query<DM, T> {
    const query = this.chain();
    if (query.searching !== undefined)
      throw new EmbeddedInvalidArgumentError("a search query is always in relevance order");
    if (query.ordered) throw new EmbeddedInvalidArgumentError("order can only be specified once");
    query.orderDir = dir;
    query.ordered = true;
    return query;
  }

  filter(predicate: FilterPredicate<DM, T>): Query<DM, T> {
    const query = this.chain();
    query.filters.push(Filter.serialize<ConvexFilterBuilder<TableInfo<DM, T>>>(predicate));
    return query;
  }

  limit(n: number): Query<DM, T> {
    integer(n, "limit", 0);
    const query = this.chain();
    query.limitCount = query.limitCount === undefined ? n : Math.min(query.limitCount, n);
    return query;
  }

  take(n: number): Promise<Doc<DM, T>[]> {
    integer(n, "take", 0);
    if (n === 0) return Promise.resolve([]);
    return this.limit(n).collect();
  }

  async collect(): Promise<Doc<DM, T>[]> {
    const query = this.use();
    const docs: StoredDoc[] = [];
    for await (const batch of query.batches(undefined, Infinity)) docs.push(...batch);
    // A plain index read is served from the store's frozen rows and shared as it is; staged rows
    // and a filtered result stay the handler's to change, and a guard hiding keys cannot freeze.
    if (query.activeOverlay() === undefined && !query.filters.length && !query.hidden()) {
      Object.freeze(docs);
    }
    return typed<DM, T>(docs);
  }

  async count(): Promise<number> {
    const query = this.use();
    query.tracker?.table(query.def.name);
    query.tracker?.authority?.readCount();
    if (
      query.searching === undefined &&
      !query.filters.length &&
      query.activeOverlay() === undefined &&
      boundsExact(query.bounds)
    ) {
      const pushed = await query.store.doc.count.read({
        table: query.def.name,
        index: query.indexName,
        bounds: query.bounds,
      });
      if (pushed !== null) return pushed;
    }
    let n = 0;
    for await (const batch of query.batches(undefined, Infinity, undefined, false))
      n += batch.length;
    return n;
  }

  async first(): Promise<Doc<DM, T> | null> {
    const [first] = await this.limit(1).collect();
    return first ?? null;
  }

  async unique(): Promise<Doc<DM, T> | null> {
    const [first, second] = await this.take(2);
    if (second !== undefined) {
      throw new EmbeddedInvalidArgumentError(
        `unique() query returned more than one result from table ${this.def.name}:\n [${first?._id}, ${second._id}, ...]`,
      );
    }
    return first ?? null;
  }

  async paginate(options: PaginationOptions): Promise<PaginationResult<Doc<DM, T>>> {
    const { numItems }: { numItems: unknown } = options;
    // convex-js `query_impl.ts` `paginate`, then convex-backend `async_syscall.rs` `query_page`.
    if (typeof numItems !== "number" || numItems < 0)
      throw new EmbeddedInvalidArgumentError(
        `\`options.numItems\` must be a positive number. Received \`${String(numItems)}\`.`,
      );
    integer(numItems, "paginate", 0);
    if (numItems === 0)
      throw new EmbeddedInvalidArgumentError("Must request at least 1 document while paginating");
    if (numItems > Meter.ROWS)
      throw new EmbeddedInvalidArgumentError(`Requested too many items: ${numItems}`);
    const refusal = Scan.refusal(options);
    if (refusal !== undefined) throw new EmbeddedInvalidArgumentError(refusal);
    const query = this.use();
    const orderFields = query.orderFields();
    const signature = query.signature();
    const cursor = PageCursor.read(options.cursor, signature);
    const anchor = cursor?.page === undefined ? undefined : query.tracker?.anchor?.(cursor.page);
    const start = anchor === undefined ? cursor : PageCursor.read(anchor, signature);
    const key = `${signature}\0${options.cursor ?? ""}`;
    const endCursor = options.endCursor ?? query.tracker?.pinned?.(key) ?? null;
    const end = PageCursor.read(endCursor, signature);
    const read = { key, pinned: end !== undefined, fields: orderFields, signature };
    if (start?.end) {
      const continueCursor = endCursor ?? PageCursor.provisional(key);
      query.tracker?.paged?.({ ...read, continueCursor, isDone: true });
      return { continueCursor, isDone: true, page: [], pageStatus: null, splitCursor: null };
    }
    const after = start === undefined ? undefined : await query.standing(start, orderFields);
    const endKey =
      end === undefined || end.end ? undefined : await query.standing(end, orderFields);
    query.windowed = query.searching === undefined && query.bounds?.[0]?.kind !== "eq";
    const plan = query.searching === undefined ? query.store.doc.plan : undefined;
    const walk =
      plan === undefined
        ? await query.pageWalked(options, after, end, endKey, orderFields)
        : await query.pagePlanned(plan, options, after, end, endKey, orderFields);
    const { page, exhausted, last } = walk;
    if (query.windowed)
      query.trackWindow(after, endKey ?? (exhausted || last === undefined ? undefined : last));
    const cursorAfter = (key: KeyTuple): string => PageCursor.encode(key, orderFields, signature);
    const continueCursor =
      endCursor !== null
        ? endCursor
        : exhausted || last === undefined
          ? PageCursor.provisional(key)
          : cursorAfter(last);
    const isDone = end === undefined ? exhausted : end.end && exhausted;
    query.tracker?.paged?.({ ...read, continueCursor, isDone });
    return {
      continueCursor,
      isDone,
      page: typed<DM, T>(page),
      splitCursor: walk.middle === undefined ? null : cursorAfter(walk.middle),
      pageStatus: walk.status,
    };
  }

  /**
   * One page as the store's executor reads it, in one call: its rows counted before any filter,
   * cut where `maximumRowsRead` or `maximumBytesRead` cut it, and ending where it ends.
   */
  private async pagePlanned(
    plan: NonNullable<QueryStore["doc"]["plan"]>,
    options: PaginationOptions,
    after: KeyTuple | undefined,
    end: PageCursor | undefined,
    endKey: KeyTuple | undefined,
    orderFields: readonly string[],
  ): Promise<PageWalk> {
    this.track();
    if (this.limitCount === 0) return { page: [], exhausted: true, status: null };
    const { docs, read } = await this.execute(plan, {
      after,
      staged: this.stagedRows(after),
      take: Math.min(end === undefined ? options.numItems : Infinity, this.limitCount ?? Infinity),
      metered: true,
      page: {
        ...(options.maximumRowsRead === undefined ? {} : { rows: options.maximumRowsRead }),
        ...(options.maximumBytesRead === undefined ? {} : { bytes: options.maximumBytesRead }),
        pinned: end !== undefined,
      },
      end: endKey,
    });
    const walked = this.walked(after, read.last, read.exhausted);
    if (walked !== undefined)
      this.meter?.range(this.def.name, this.indexName ?? CREATION_INDEX, walked);
    // A page a limit cut ends after the last row it read, whether or not that row passed.
    const kept = docs.at(-1);
    const last = read.cut
      ? read.last
      : kept === undefined
        ? undefined
        : this.key(kept, orderFields);
    return {
      page: docs,
      exhausted: read.exhausted,
      ...(last === undefined ? {} : { last }),
      ...(read.middle === undefined ? {} : { middle: read.middle }),
      status: Scan.status(options, read.cut, read.read, read.scanned, docs.length),
    };
  }

  /** One page as JavaScript walks it: a search's, or a virtual system table's. */
  private async pageWalked(
    options: PaginationOptions,
    after: KeyTuple | undefined,
    end: PageCursor | undefined,
    endKey: KeyTuple | undefined,
    orderFields: readonly string[],
  ): Promise<PageWalk> {
    // Convex does not hold a search to `maximumRowsRead` or `maximumBytesRead`.
    const scan =
      this.searching === undefined ? new Scan<StoredDoc>(options, end !== undefined) : undefined;
    const batches =
      scan !== undefined
        ? this.batches(after, options.numItems, scan)
        : this.searchBatches(after, options.numItems, after === undefined, (kept) => {
            const last = kept.at(-1);
            if (last === undefined) return false;
            if (endKey !== undefined)
              return this.compareKeys(this.key(last, orderFields), endKey) > 0;
            return end === undefined && kept.length >= options.numItems;
          });
    const page: StoredDoc[] = [];
    let exhausted = true;
    outer: for await (const batch of batches) {
      for (const doc of batch) {
        if (endKey !== undefined && this.compareKeys(this.key(doc, orderFields), endKey) > 0) {
          exhausted = false;
          break outer;
        }
        page.push(doc);
        if (end === undefined && page.length >= options.numItems) {
          exhausted = false;
          break outer;
        }
      }
    }
    if (exhausted) scan?.drained();
    // A page a limit cut ends after the last row it read, whether or not that row passed.
    const cut = scan?.cut === true ? scan.last : undefined;
    if (cut !== undefined) exhausted = false;
    const last = cut ?? page.at(-1);
    const middle = scan?.middle;
    return {
      page,
      exhausted,
      ...(last === undefined ? {} : { last: this.key(last, orderFields) }),
      ...(middle === undefined ? {} : { middle: this.key(middle, orderFields) }),
      status: scan?.status(page.length) ?? null,
    };
  }

  async *[Symbol.asyncIterator](): AsyncIterator<Doc<DM, T>> {
    for await (const batch of this.use().batches()) {
      for (const doc of batch) yield typed<DM, T>(doc);
    }
  }

  private source(method: string): Query<DM, T> {
    if (!this.initializer) {
      throw new EmbeddedInvalidArgumentError(
        `${method} can only be called on a table query initializer.`,
      );
    }
    return this.chain();
  }

  /** The query a step narrows: the initializer stays reusable, anything else is used in place. */
  private chain(): Query<DM, T> {
    if (this.initializer) {
      return new Query(
        this.store,
        this.def,
        this.overlay,
        this.tracker,
        this.view,
        this.disclosure,
        this.meter,
        false,
      );
    }
    if (this.consumed) {
      throw new EmbeddedInvalidArgumentError(
        "A query can only be chained once and can't be chained after iteration begins.",
      );
    }
    return this;
  }

  private use(): Query<DM, T> {
    const query = this.chain();
    query.consumed = true;
    return query;
  }

  // Every stored row passed schema validation on write, so a raw row is the table's document.
  /**
   * `scan` counts each row in range before the filters test it, and ends the read once spent; the
   * transaction's meter charges the same rows, and the keys walked once the read ends (a `count`
   * is the table's tally, which Convex charges nothing for).
   */
  private async *batches(
    after?: KeyTuple,
    limitHint?: number,
    scan?: Scan<StoredDoc>,
    metered = true,
  ): AsyncGenerator<readonly StoredDoc[], void, undefined> {
    if (this.searching !== undefined) {
      yield* this.searchBatches(after, limitHint, true);
      return;
    }
    this.track();
    if (this.limitCount === 0) return;
    const plan = this.store.doc.plan;
    if (plan !== undefined) {
      yield* this.planned(plan, after, limitHint, metered);
      return;
    }
    const orderFields = this.orderFields();
    const byOrder = (a: StoredDoc, b: StoredDoc): number =>
      this.compareKeys(this.key(a, orderFields), this.key(b, orderFields));
    const overlay = this.activeOverlay();
    const staged = overlay ? this.staged(overlay, orderFields, after) : undefined;
    let next = staged?.next().value;
    const slack = overlay?.shadows ?? 0;
    // A read takes what it will consume: its limit, or everything for a collect; an iteration
    // that may stop at any row starts at one and doubles, so it reads at most twice what it took.
    const hint = Math.min(limitHint ?? 1, this.limitCount ?? Infinity);
    const firstPage = Math.min(hint + slack + (after === undefined ? 0 : 1), DEFAULT_READ_PAGE);

    let emitted = 0;
    const limit = this.limitCount;
    const beyond = (doc: StoredDoc): boolean =>
      after === undefined || this.compareKeys(this.key(doc, orderFields), after) > 0;
    const inside = (doc: StoredDoc): boolean => this.matchesBounds(doc) && beyond(doc);
    const kept = (doc: StoredDoc): boolean => this.passes(doc);

    const { bounds, def } = this;
    const resumeAfterKey = after?.map((value) => column(value, "index key"));
    // The store answers only rows its index holds within the bounds, so its own rows skip the
    // check; a pending or undefined endpoint, and a row a draft or device field rewrote, are
    // checked.
    const exact = boundsExact(bounds);
    const watch = this.watcher();
    const merge = watch ? this.disclosure?.fields(def.name) : undefined;
    const meter = metered ? this.meter : undefined;
    let last: StoredDoc | undefined;
    let exhausted = false;
    const consume = (row: StoredDoc): void => {
      scan?.read(row);
      meter?.read(def, row);
      last = row;
    };
    let cursor: string | undefined;
    let pageSize = firstPage;
    try {
      for (;;) {
        const read = await this.store.doc.page.read({
          table: def.name,
          index: this.indexName,
          bounds,
          order: this.orderDir,
          pageSize,
          cursor,
          resumeAfterKey: cursor === undefined ? resumeAfterKey : undefined,
          merge,
        });
        this.recordPage(read.docs);
        const stored = exact && watch === undefined ? beyond : inside;
        const out: StoredDoc[] = [];
        const handed: Handed = [];
        for (const raw of read.docs) {
          const doc = watch ? watch(raw, handed) : raw;
          for (; next !== undefined && byOrder(next, doc) < 0; next = staged?.next().value) {
            if (!inside(next)) continue;
            if (scan?.spent) break;
            consume(next);
            if (kept(next)) {
              out.push(Value.clone(next));
              if (limit !== undefined && ++emitted >= limit) {
                yield out;
                return;
              }
            }
          }
          if (scan?.cut) break;
          if (overlay?.deleted.has(doc._id) || overlay?.has(doc._id)) continue;
          if (!stored(doc)) continue;
          if (scan?.spent) break;
          consume(raw);
          if (kept(doc)) {
            out.push(doc);
            if (limit !== undefined && ++emitted >= limit) {
              yield out;
              return;
            }
          }
        }
        if (out.length) yield out;
        if (scan?.cut) return;
        if (read.cursor === null) break;
        cursor = read.cursor;
        pageSize = Math.min(pageSize * 2, DEFAULT_READ_PAGE);
      }

      const out: StoredDoc[] = [];
      exhausted = true;
      for (; next !== undefined; next = staged?.next().value) {
        if (!inside(next)) continue;
        if (scan?.spent) {
          exhausted = false;
          break;
        }
        consume(next);
        if (kept(next)) {
          out.push(Value.clone(next));
          if (limit !== undefined && ++emitted >= limit) {
            exhausted = false;
            break;
          }
        }
      }
      if (out.length) yield out;
    } finally {
      const walked = this.walked(
        after,
        last === undefined ? undefined : this.key(last, orderFields),
        exhausted,
      );
      if (walked !== undefined) meter?.range(def.name, this.indexName ?? CREATION_INDEX, walked);
    }
  }

  /**
   * The rows the store's executor hands on, a chunk at a time: each call walks on past where the
   * last stood, with the staged rows it has not read yet, and an iteration asking past a chunk
   * takes twice as many the next time.
   */
  private async *planned(
    plan: NonNullable<QueryStore["doc"]["plan"]>,
    after: KeyTuple | undefined,
    limitHint: number | undefined,
    metered: boolean,
  ): AsyncGenerator<readonly StoredDoc[], void, undefined> {
    const limit = this.limitCount ?? Infinity;
    let staged = this.stagedRows(after);
    let position: KeyTuple | undefined = after;
    let hint = Math.min(limitHint ?? 1, limit);
    let emitted = 0;
    let last: KeyTuple | undefined;
    let exhausted = false;
    try {
      for (;;) {
        const { docs, read } = await this.execute(plan, {
          after: position,
          staged,
          take: Math.min(hint, limit - emitted),
          metered,
        });
        last = read.last ?? last;
        emitted += docs.length;
        staged = staged.slice(read.staged);
        position = read.after ?? position;
        if (docs.length > 0) yield docs;
        if (read.exhausted) {
          exhausted = true;
          return;
        }
        if (emitted >= limit) return;
        hint *= 2;
      }
    } finally {
      const walked = this.walked(after, last, exhausted);
      if (walked !== undefined && metered)
        this.meter?.range(this.def.name, this.indexName ?? CREATION_INDEX, walked);
    }
  }

  /**
   * One call of the store's executor: the rows it hands on, the store's watched and the staged
   * ones as the handler staged them, interleaved in walk order, the rows it read charged to the
   * transaction and the collaborative fields a filter read disclosed.
   */
  private async execute(
    plan: NonNullable<QueryStore["doc"]["plan"]>,
    options: {
      after: KeyTuple | undefined;
      staged: PlanSpec["staged"];
      take: number;
      metered: boolean;
      page?: PlanSpec["page"];
      end?: KeyTuple;
    },
  ): Promise<{ docs: StoredDoc[]; read: PlanRead }> {
    const { def } = this;
    const watch = this.watcher();
    const meter = options.metered ? this.meter : undefined;
    const merge = watch ? this.disclosure?.fields(def.name) : undefined;
    const key = (tuple: KeyTuple | undefined) => tuple?.map((value) => column(value, "index key"));
    const after = key(options.after);
    const end = key(options.end);
    const read = await plan.read({
      table: def.name,
      ...(this.indexName === undefined ? {} : { index: this.indexName }),
      ...(this.bounds === undefined ? {} : { bounds: this.bounds }),
      order: this.orderDir,
      ...(after === undefined ? {} : { after }),
      ...(merge === undefined ? {} : { merge }),
      filters: this.filters,
      declared: watch ? (def.mergeFields ?? []).map(({ field }) => field) : [],
      staged: options.staged,
      shadowed: this.activeOverlay()?.hidden() ?? [],
      take: options.take,
      ...(options.page === undefined ? {} : { page: options.page }),
      ...(end === undefined ? {} : { end }),
      budget: meter?.budget ?? { rows: Infinity, bytes: Infinity },
      hosted: meter?.hosted(def) ?? 0,
    });
    meter?.charge(def, read.read, read.bytes);
    if (read.disclosed.length > 0) this.disclosure?.touch(def.name, read.disclosed);
    this.recordPage(read.docs);
    const docs: StoredDoc[] = [];
    const handed: Handed = [];
    let at = 0;
    for (const source of read.order) {
      const doc = source === 0 ? read.docs[at++] : options.staged[source - 1]?.doc;
      if (doc === undefined)
        throw new EmbeddedInvariantError(`the ${def.name} plan handed on a row it did not read`);
      docs.push(source !== 0 ? Value.clone(doc) : watch ? watch(doc, handed) : doc);
    }
    return { docs, read };
  }

  /** The staged rows inside the query's range and past `after`, in its order, each with its key. */
  private stagedRows(after: KeyTuple | undefined): PlanSpec["staged"] {
    const overlay = this.activeOverlay();
    if (overlay === undefined) return [];
    const orderFields = this.orderFields();
    return [...this.staged(overlay, orderFields, after)].map((doc) => ({
      doc,
      key: this.key(doc, orderFields).map((value) => column(value, "index key")),
    }));
  }

  /**
   * Whether `row`, one the executor does not walk (a search's or a virtual system table's), passes
   * every filter, as the store evaluates them. Each collaborative field a filter names is read off
   * `handed`, the row as the handler receives it, which builds it on first read.
   */
  private passes(row: StoredDoc, handed: StoredDoc = row): boolean {
    if (this.filters.length === 0) return true;
    this.named ??= this.collaborative();
    let evaluated = row;
    if (handed !== row && this.named.length > 0) {
      evaluated = { ...row };
      for (const key of this.named) evaluated[key] = handed[key];
    }
    return this.store.doc.filter.read(this.filters, [evaluated])[0] === true;
  }

  /** The top-level keys holding a collaborative field that a filter's field path starts at. */
  private collaborative(): string[] {
    const roots = new Set<string>();
    const walk = (json: JSONValue): void => {
      if (typeof json !== "object" || json === null) return;
      if (Array.isArray(json)) {
        for (const item of json) walk(item);
        return;
      }
      for (const [key, operand] of Object.entries(json)) {
        if (key === "$field" && typeof operand === "string")
          roots.add(operand.replace(/^\.+/u, "").split(".")[0] ?? "");
        else if (key !== "$literal") walk(operand);
      }
    };
    for (const filter of this.filters) walk(filter);
    const keys = (this.def.mergeFields ?? []).map(({ field }) => field.split(".")[0] ?? field);
    return [...new Set(keys)].filter((key) => roots.has(key));
  }

  /**
   * The keys a read walked, as Convex files them (`index_range.rs` `start_next`): from its start
   * to past the last row it read, or to its range's end once it ran out; nothing when it read no
   * row and did not run out.
   */
  private walked(
    after: KeyTuple | undefined,
    last: KeyTuple | undefined,
    exhausted: boolean,
  ): Interval | undefined {
    if (!exhausted && last === undefined) return undefined;
    const prefix: unknown[] = [];
    let range: Extract<Bound, { kind: "range" }> | undefined;
    for (const bound of this.bounds ?? []) {
      if (bound.kind === "eq") prefix.push(bound.value);
      else range = bound;
    }
    const lower: End =
      range?.lowerInclusive === undefined
        ? { key: prefix, side: -1 }
        : { key: [...prefix, range.lower], side: range.lowerInclusive ? -1 : 1 };
    const upper: End =
      range?.upperInclusive === undefined
        ? { key: prefix, side: 1 }
        : { key: [...prefix, range.upper], side: range.upperInclusive ? 1 : -1 };
    const descending = this.orderDir === "desc";
    const side = descending ? -1 : 1;
    const start: End | undefined = after === undefined ? undefined : { key: after, side };
    const stop: End | undefined = exhausted || last === undefined ? undefined : { key: last, side };
    return descending
      ? { lower: stop ?? lower, upper: start ?? upper }
      : { lower: start ?? lower, upper: stop ?? upper };
  }

  /**
   * A search's rows in relevance order past `after`, with the mutation's staged rows of the table
   * laid over the store's. Every answer is one store state's, as every read of a Convex query is
   * at one timestamp: the ranking reads the bodies of its leading rows, and each later chunk of
   * twice as many reads its bodies at the state the ranking read, so a handler that stops early
   * reads no body past it. A chunk the store moved under ranks again with every body up to it,
   * and carries on only when the rows already taken stand as they were; otherwise a run that has
   * handed none to its handler starts over on the new ranking, and one that has asks its
   * disclosure to run again, answering nothing. A mutation, which cannot run again, holds the
   * store's gate for its run, so only commits that write no table move the store under it and
   * its rows always stand. A read from the start (`capped`) that asks past the 1024th ranked
   * result fails, as Convex's does; a page past a cursor ends at the last of them.
   *
   * @param enough Whether the rows kept so far answer the caller, beside the query's limit.
   */
  private async *searchBatches(
    after: KeyTuple | undefined,
    limitHint: number | undefined,
    capped: boolean,
    enough?: (kept: readonly StoredDoc[]) => boolean,
  ): AsyncGenerator<readonly StoredDoc[], void, undefined> {
    const search = this.searching;
    const reader = this.store.doc.search;
    if (search === undefined) return;
    this.tracker?.table(this.def.name);
    this.tracker?.authority?.readRange(false);
    if (this.limitCount === 0) return;
    const overlay = this.activeOverlay();
    const staged =
      overlay === undefined
        ? []
        : [...overlay.ordered(["_creationTime", "_id"]).walk(() => true, false)];
    const staging = new Map(staged.map((doc) => [doc._id, doc]));
    const deleted = overlay === undefined ? [] : [...overlay.deleted];
    const watch = this.watcher();
    const merge = watch ? this.disclosure?.fields(this.def.name) : undefined;
    const together: Handed = [];
    const again = this.disclosure;
    const limit = this.limitCount;
    const spec = {
      table: this.def.name,
      index: search.index,
      query: search.query,
      filters: search.filters,
      staged,
      deleted,
      ...(after === undefined
        ? {}
        : {
            after: {
              score: Number(after[0]),
              creationTime: Number(after[1]),
              id: String(after[2]),
            },
          }),
    };
    let rows = Math.min(limitHint ?? 1, limit ?? Infinity, LIMITS.searchResults);
    let ranked = await reader.read(spec, rows, merge);
    let bodies = new Map(ranked.page.docs.map((doc) => [doc._id, doc]));
    /** The rows taken so far, as the store held them, in rank order. */
    const taken: StoredDoc[] = [];
    const kept: StoredDoc[] = [];
    let out: StoredDoc[] = [];
    let handed = false;
    // A ranking read again takes its rows again; Convex fetches each result once.
    let charged = 0;
    for (;;) {
      const read = Math.min(rows, ranked.ids.length);
      let answered = false;
      while (taken.length < read && !answered) {
        const at = taken.length;
        const id = ranked.ids[at] ?? "";
        const stored = staging.get(id) ?? bodies.get(id);
        if (stored === undefined)
          throw new EmbeddedInvariantError(`the search ranked ${id} without reading its row`);
        taken.push(stored);
        if (taken.length > charged) {
          charged = taken.length;
          this.meter?.point(this.def.name, stored._id);
          this.meter?.read(this.def, stored);
        }
        this.tracker?.doc?.(this.def.name, stored._id);
        const doc = watch ? watch(stored, together) : stored;
        this.scores.set(doc._id, ranked.scores[at] ?? 0);
        if (!this.passes(stored, doc)) continue;
        kept.push(doc);
        out.push(doc);
        answered = (limit !== undefined && kept.length >= limit) || enough?.(kept) === true;
      }
      if (answered || read >= ranked.ids.length) {
        if (!answered && capped && ranked.capped) {
          throw new EmbeddedInvalidArgumentError(
            `Search query scanned too many documents (fetched ${LIMITS.searchResults}). Consider using a smaller limit, paginating the query, or using a filter field to limit the number of documents pulled from the search index.`,
          );
        }
        if (out.length) yield out;
        return;
      }
      if (out.length) {
        handed = true;
        yield out;
        out = [];
      }
      rows = Math.min(rows * 2, LIMITS.searchResults);
      const ids: string[] = [];
      const times: number[] = [];
      for (let at = read; at < Math.min(rows, ranked.ids.length); at++) {
        const id = ranked.ids[at] ?? "";
        if (staging.has(id)) continue;
        ids.push(id);
        times.push(ranked.times[at] ?? 0);
      }
      const page = await reader.rows.read(this.def.name, ids, times, ranked.version, merge);
      if (page !== undefined) {
        for (const doc of page.docs) bodies.set(doc._id, doc);
        continue;
      }
      const moved = await reader.read(spec, rows, merge);
      const held = new Map(moved.page.docs.map((doc) => [doc._id, doc]));
      const stands = taken.every((doc, at) => {
        const id = moved.ids[at];
        const now = id === undefined ? undefined : (staging.get(id) ?? held.get(id));
        return (
          id === ranked.ids[at] &&
          moved.scores[at] === ranked.scores[at] &&
          now !== undefined &&
          Value.equal(now, doc)
        );
      });
      ranked = moved;
      bodies = held;
      if (stands) continue;
      if (handed) {
        if (again === undefined)
          throw new EmbeddedInvariantError(
            `the store moved the ${this.def.name} rows a mutation's search handed on while it held the store's gate`,
          );
        again.stale();
        return;
      }
      taken.length = 0;
      kept.length = 0;
      out = [];
    }
  }

  /**
   * The staged rows inside the query's bounds, in its order and past `after`. The rows matching
   * an index range are contiguous in that index's order, so the walk seeks to the first and stops
   * at the first row past the range.
   */
  private *staged(
    overlay: QueryOverlay,
    orderFields: readonly string[],
    after: KeyTuple | undefined,
  ): Generator<StoredDoc, void, undefined> {
    const descending = this.orderDir === "desc";
    const seek: unknown[] = [];
    let inclusive = true;
    for (const bound of this.bounds ?? []) {
      if (bound.kind === "eq") {
        seek.push(bound.value);
        continue;
      }
      const edge = descending ? bound.upper : bound.lower;
      const edgeInclusive = descending ? bound.upperInclusive : bound.lowerInclusive;
      if (edgeInclusive !== undefined) {
        seek.push(edge);
        inclusive = edgeInclusive;
      }
    }
    const reached = (doc: StoredDoc): boolean => {
      for (const [index, value] of seek.entries()) {
        const order = Value.compare(fieldValue(doc, this.indexFields[index] ?? ""), value);
        if (order !== 0) return descending ? order < 0 : order > 0;
      }
      return inclusive;
    };
    const start = (doc: StoredDoc): boolean =>
      reached(doc) &&
      (after === undefined || this.compareKeys(this.key(doc, orderFields), after) > 0);
    for (const doc of overlay.ordered(orderFields).walk(start, descending)) {
      if (!this.matchesBounds(doc)) return;
      yield doc;
    }
  }

  /** Whether the function's disclosure watches what it reads of this table's rows. */
  private hidden(): boolean {
    return this.disclosure !== undefined && (this.def.mergeFields?.length ?? 0) > 0;
  }

  /** Each row as the function sees it, its collaborative field reads recorded, when they are. */
  private watcher(): ((doc: StoredDoc, handed: Handed) => StoredDoc) | undefined {
    const { def, disclosure } = this;
    if (disclosure === undefined || !this.hidden()) return undefined;
    const fields = def.mergeFields ?? [];
    return (doc, handed) => disclosure.watch(def.name, doc, fields, handed);
  }

  private activeOverlay(): QueryOverlay | undefined {
    const overlay = this.overlay();
    return overlay && !overlay.empty ? overlay : undefined;
  }

  private orderFields(): string[] {
    if (this.searching !== undefined) return [...SEARCH_ORDER];
    return [...new Set([...this.indexFields, "_creationTime", "_id"])];
  }

  /** What a cursor of this read stands for: the range it walks, so another read cannot use it. */
  private signature(): string {
    const column = (value: ColValue | undefined): JSONValue => {
      if (value === undefined) return [];
      if (typeof value === "object" && value !== null) return ["commitTs"];
      return [Value.convexJson(value)];
    };
    const search = this.searching;
    if (search !== undefined) {
      return JSON.stringify({
        table: this.def.name,
        search: search.index,
        query: search.query,
        filters: search.filters.map(({ field, value }) => [field, column(value)]),
      });
    }
    return JSON.stringify({
      table: this.def.name,
      index: this.indexName ?? null,
      order: this.orderDir,
      bounds: (this.bounds ?? []).map((bound) =>
        bound.kind === "eq"
          ? ["eq", column(bound.value)]
          : [
              "range",
              column(bound.lower),
              bound.lowerInclusive ?? null,
              column(bound.upper),
              bound.upperInclusive ?? null,
            ],
      ),
    });
  }

  /**
   * Where `cursor` stands: at its row's key now, while the row keeps the values the cursor read
   * there, else at the key the cursor holds. A row created offline takes the deployment's creation
   * time once its push applies, so a cursor minted before that stands at its row, not at a time
   * the row no longer has.
   */
  private async standing(cursor: PageCursor, orderFields: readonly string[]): Promise<KeyTuple> {
    const { key } = cursor;
    if (this.searching !== undefined) return key;
    const rowId = key.at(-1);
    if (typeof rowId !== "string") return key;
    const [row] = await this.store.doc.read(this.def.name, [rowId]);
    if (row === undefined) return key;
    const current = this.key(row, orderFields);
    const stands = orderFields.every(
      (field, index) =>
        field === "_creationTime" || Value.compare(current[index], key[index]) === 0,
    );
    return stands ? current : key;
  }

  private key(doc: StoredDoc, orderFields: readonly string[]): KeyTuple {
    if (this.searching !== undefined)
      return [this.scores.get(doc._id) ?? 0, doc._creationTime, doc._id];
    return orderFields.map((field) => fieldValue(doc, field));
  }

  private compareKeys(a: KeyTuple, b: KeyTuple): number {
    for (let i = 0; i < a.length; i += 1) {
      const c = Value.compare(a[i], b[i]);
      if (c !== 0) return this.orderDir === "desc" ? -c : c;
    }
    return 0;
  }

  /** Records a page's reads with the tracker. */
  private recordPage(docs: readonly StoredDoc[]): void {
    for (const doc of docs) this.tracker?.doc?.(this.def.name, doc._id);
    this.tracker?.authority?.readRange(this.indexName !== undefined);
  }

  // An index-bounded read is tracked by its bounds so a later write invalidates the watcher only
  // when the written row can fall inside them: a leading equality by its value, a range by its
  // interval of keys. A page is tracked by the window of keys it covers once `paginate` has read
  // it; anything else reads the table wholesale.
  private track(): void {
    const tracker = this.tracker;
    if (tracker === undefined) return;
    const [first] = this.bounds ?? [];
    const field = this.indexFields[0];
    if (first?.kind === "eq" && field !== undefined && tracker.scan !== undefined) {
      tracker.scan(this.def.name, (doc) => this.matchesBounds(doc), {
        field,
        value: first.value,
      });
      return;
    }
    if (this.windowed) return;
    if (first?.kind === "range") {
      tracker.range(
        this.def.name,
        this.indexName ?? CREATION_INDEX,
        this.orderFields(),
        this.boundInterval(),
        (doc) => this.matchesBounds(doc),
      );
      return;
    }
    tracker.table(this.def.name);
  }

  /** The keys the leading range bound admits, as an interval over the index's first field. */
  private boundInterval(): Interval {
    const [first] = this.bounds ?? [];
    if (first?.kind !== "range") return { lower: undefined, upper: undefined };
    return {
      lower:
        first.lowerInclusive === undefined
          ? undefined
          : { key: [first.lower], side: first.lowerInclusive ? -1 : 1 },
      upper:
        first.upperInclusive === undefined
          ? undefined
          : { key: [first.upper], side: first.upperInclusive ? 1 : -1 },
    };
  }

  /**
   * Tracks a page's window: the keys past its start up to the key it stops at (its pinned end, or
   * the last row when it stopped full), unbounded where it read to the range's end, narrowed to
   * the leading range bound on a side it leaves open.
   */
  private trackWindow(after: KeyTuple | undefined, cut: KeyTuple | undefined): void {
    const tracker = this.tracker;
    if (tracker === undefined) return;
    const bound = this.boundInterval();
    // The row a page starts past stays out of it and the row it stops at stays in, so in key
    // order both ends stand after their rows ascending and before them descending.
    const side = this.orderDir === "desc" ? -1 : 1;
    const start: End | undefined = after === undefined ? undefined : { key: after, side };
    const stop: End | undefined = cut === undefined ? undefined : { key: cut, side };
    const interval: Interval =
      this.orderDir === "desc"
        ? { lower: stop ?? bound.lower, upper: start ?? bound.upper }
        : { lower: start ?? bound.lower, upper: stop ?? bound.upper };
    const fields = this.orderFields();
    tracker.range(
      this.def.name,
      this.indexName ?? CREATION_INDEX,
      fields,
      interval,
      (doc) => this.matchesBounds(doc) && Intervals.holds(interval, this.key(doc, fields)),
    );
  }

  private matchesBounds(doc: StoredDoc): boolean {
    return (this.bounds ?? []).every((bound, index) => {
      const value = fieldValue(doc, this.indexFields[index] ?? "");
      if (bound.kind === "eq") return Value.compare(value, bound.value) === 0;
      const low = bound.lowerInclusive === undefined ? 1 : Value.compare(value, bound.lower);
      const high = bound.upperInclusive === undefined ? -1 : Value.compare(value, bound.upper);
      return (
        (bound.lowerInclusive === true ? low >= 0 : low > 0) &&
        (bound.upperInclusive === true ? high <= 0 : high < 0)
      );
    });
  }
}

function integer(value: number, method: string, min: number): void {
  if (!Number.isSafeInteger(value) || value < min) {
    throw new EmbeddedInvalidArgumentError(
      `${method}: n must be a ${min === 0 ? "non-negative" : "positive"} integer`,
    );
  }
}

function boundsPending(bounds: Bound[] | undefined): boolean {
  return (
    bounds?.some((bound) =>
      bound.kind === "eq"
        ? bound.value === PENDING_COMMIT_TS
        : bound.lower === PENDING_COMMIT_TS || bound.upper === PENDING_COMMIT_TS,
    ) === true
  );
}

// A bound against `undefined` is a real bound to the engine and none to the store's counter.
function boundsExact(bounds: Bound[] | undefined): boolean {
  return (
    !boundsPending(bounds) &&
    !bounds?.some(
      (bound) =>
        bound.kind === "range" &&
        ((bound.lower === undefined && bound.lowerInclusive !== undefined) ||
          (bound.upper === undefined && bound.upperInclusive !== undefined)),
    )
  );
}

interface CursorBoundary {
  rowId: string;
  values: Array<{ field: string; value?: JSONValue; missing?: true }>;
}

/** A page's continuation: the order key of its last row, or the end of the range. */
export class PageCursor {
  static readonly END = base64url(JSON.stringify({ e: true }));

  private constructor(
    readonly text: string,
    private readonly fields: readonly string[],
    private readonly keys: readonly JSONValue[],
    private readonly missing: ReadonlySet<number>,
    private readonly query: string | undefined,
    /** The page a provisional end stands at the end of, by `PageCursor.page`. */
    readonly page?: string,
  ) {}

  /** The name a paginated read's end is pinned under, wherever a cursor names it. */
  static page(key: string): string {
    return sha256Text(key);
  }

  /**
   * The end of the done page `key` reads, wherever that page first pins: the end of the range,
   * or the row its first complete answer stops at. A page chained from it starts there.
   */
  static provisional(key: string): string {
    return base64url(JSON.stringify({ e: true, p: PageCursor.page(key) }));
  }

  static encode(key: KeyTuple, fields: readonly string[], query: string): string {
    const missing: number[] = [];
    const values = key.map((value, i) => {
      if (value === undefined) {
        missing.push(i);
        return null;
      }
      return Value.convexJson(Value.check(value));
    });
    return base64url(JSON.stringify({ f: fields, k: values, u: missing, q: query }));
  }

  /** The cursor just past `doc` in the order `read` walks. */
  static after(doc: StoredDoc, read: Pick<Paged, "fields" | "signature">): string {
    return PageCursor.encode(
      read.fields.map((field) => fieldValue(doc, field)),
      read.fields,
      read.signature,
    );
  }

  /**
   * Whether two cursors of one read stand at one place: the same text, or the same row at the same
   * values, whatever creation time each read the row at.
   */
  static same(left: string, right: string): boolean {
    if (left === right) return true;
    const [a, b] = [PageCursor.decode(left), PageCursor.decode(right)];
    if (a === undefined || b === undefined || a.end || b.end || a.query !== b.query) return false;
    const [x, y] = [a.key, b.key];
    return (
      x.length === y.length &&
      a.fields.every(
        (field, index) =>
          field === b.fields[index] &&
          (field === "_creationTime" || Value.compare(x[index], y[index]) === 0),
      )
    );
  }

  /** The cursor `value` carries, the end marker included; anything else decodes to `undefined`. */
  static decode(value: unknown): PageCursor | undefined {
    if (typeof value !== "string") return undefined;
    if (value === PageCursor.END) return new PageCursor(value, [], [], new Set(), undefined);
    let parsed: JSONValue;
    try {
      parsed = Value.parse(unbase64url(value));
    } catch {
      return undefined;
    }
    if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) return undefined;
    const { f: fields, k: keys, u: missing, q: query, e: end, p: page } = parsed;
    if (end === true && typeof page === "string")
      return new PageCursor(value, [], [], new Set(), undefined, page);
    if (
      !Array.isArray(fields) ||
      !Array.isArray(keys) ||
      !Array.isArray(missing) ||
      fields.length !== keys.length ||
      !fields.every((field) => typeof field === "string") ||
      !missing.every((index) => typeof index === "number")
    ) {
      return undefined;
    }
    return new PageCursor(
      value,
      fields,
      keys,
      new Set(missing),
      typeof query === "string" ? query : undefined,
    );
  }

  /** The cursor a request carries; one that is not ours, or came from another read, is refused. */
  static read(text: string | null, query: string): PageCursor | undefined {
    if (text === null) return undefined;
    const cursor = PageCursor.decode(text);
    if (cursor === undefined)
      throw new EmbeddedInvalidArgumentError(`invalid pagination cursor: ${text}`);
    if (!cursor.end && cursor.query !== query) {
      throw new EmbeddedInvalidArgumentError(
        "Tried to run a query starting from a cursor, but it looks like this cursor is from a different query.",
      );
    }
    return cursor;
  }

  get end(): boolean {
    return this.text === PageCursor.END || this.page !== undefined;
  }

  get key(): KeyTuple {
    return this.keys.map((value, i) => (this.missing.has(i) ? undefined : Value.convex(value)));
  }

  /** The row the cursor stands after, or `undefined` at the end of the range. */
  get boundary(): CursorBoundary | undefined {
    if (this.end) return undefined;
    const rowId = this.keys.at(-1);
    if (typeof rowId !== "string" || this.missing.has(this.keys.length - 1)) {
      throw new EmbeddedInvalidArgumentError("pagination cursor has no document boundary");
    }
    return {
      rowId,
      values: this.fields.map((field, index) =>
        this.missing.has(index) ? { field, missing: true } : { field, value: this.keys[index] },
      ),
    };
  }
}

// The one place a stored row becomes the table's typed document: rows passed schema validation
// on write, and the schema is what the data model was generated from.
export function typed<DM extends GenericDataModel, T extends TableNamesInDataModel<DM>>(
  doc: StoredDoc,
): Doc<DM, T>;
export function typed<DM extends GenericDataModel, T extends TableNamesInDataModel<DM>>(
  docs: StoredDoc[],
): Doc<DM, T>[];
export function typed<DM extends GenericDataModel, T extends TableNamesInDataModel<DM>>(
  doc: Promise<StoredDoc | null>,
): Promise<Doc<DM, T> | null>;
export function typed(docs: StoredDoc | StoredDoc[] | Promise<StoredDoc | null>): unknown {
  return docs;
}
