import {
  EmbeddedInvalidArgumentError,
  EmbeddedInvariantError,
  EmbeddedUnsupportedError,
} from "../lib/error";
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
import { convexToJson } from "convex/values";
import type { JSONValue } from "convex/values";
import {
  DEFAULT_READ_PAGE,
  type Bound,
  type ColValue,
  type DocPage,
  type IndexDef,
  PENDING_COMMIT_TS,
  type RuntimeStorageReader,
  type SearchKey,
  type StoredDoc,
  type TableDef,
} from "../storage/types";
import { base64url, unbase64url } from "../lib/base64";
import { hashDocument, hashValue } from "../lib/hash";
import { fieldValue } from "../schema/field";
import {
  disclosedFields,
  guardDisclosure,
  hidesMergeFields,
  omitHiddenFields,
  type DisclosureMap,
} from "../schema/disclosure";
import type { ReadAuthority } from "./cache";
import { Value } from "./value";
import { column } from "./doc";
import type { Ordered } from "./ordered";

interface ReadBound {
  field: string;
  value: JSONValue;
  inclusive: boolean;
  commitTs?: true;
}

interface ReadEquality {
  field: string;
  value: JSONValue;
  commitTs?: true;
}

export interface ReadRange {
  table: string;
  index: string;
  equality: ReadEquality[];
  limit?: number;
  lower?: ReadBound;
  upper?: ReadBound;
  order: "asc" | "desc";
}

export type BaseVersion =
  | {
      table: string;
      id: string;
      version: number;
      /** The row as the read saw it, or `null` when it was absent. */
      row: StoredDoc | null;
      /** The merge field paths the plain hashes leave out. */
      omitted: readonly string[];
      /** The top-level fields the mutation read or wrote, or `"row"` once it read every one. */
      fields: Set<string> | "row";
      merge: Array<{ field: string; epoch: number; cursor?: string }>;
    }
  | (ReadRange & {
      members: string[];
      memberHashes: string[];
      membersHash: string;
      version: number;
    });

/** A scan's leading equality: only a row whose `field` holds `value` can match it. */
export interface ScanPoint {
  field: string;
  value: unknown;
}

export interface ReadTracker {
  doc?(table: string, id: string): void;
  table(table: string): void;
  scan?(table: string, match: (doc: StoredDoc) => boolean, point?: ScanPoint): void;
  range?(
    range: ReadRange,
    members: string[],
    memberHashes: string[],
    membersHash: string,
    version: number,
  ): void;
  point?(base: Extract<BaseVersion, { id: string }>): void;
  /** Marks `field` of a point-read row as read or written; `undefined` marks the whole row. */
  field?(table: string, id: string, field: string | undefined): void;
  /** The end a watch pinned the paginated read `key` names at: Convex's query journal. */
  pinned?(key: string): string | undefined;
  paged?(read: Paged): void;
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

/** The rows a mutation staged over one table, as its queries read them. */
export interface QueryOverlay {
  readonly deleted: ReadonlySet<string>;
  readonly shadows: number;
  readonly empty: boolean;
  has(id: string): boolean;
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
    if (expression.filters.length > SEARCH_FILTERS) {
      throw new EmbeddedInvalidArgumentError(
        `a search query takes at most ${SEARCH_FILTERS} filter expressions`,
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

/** Convex's filter-expression bound on a search query. */
const SEARCH_FILTERS = 8;
/** The results a search query ranks (Convex's `MAX_CANDIDATE_REVISIONS`). */
const SEARCH_RESULTS = 1024;
/** The order key a search walks: its score, then creation time, then id, all descending. */
const SEARCH_ORDER = ["$score", "_creationTime", "_id"] as const;

type KeyTuple = readonly unknown[];

const FIRST_PAGE = 64;
const MAX_COMMIT_TS = (1n << 63n) - 1n;
const MIN_PAGE = 16;

/**
 * One table read as Convex's `QueryInitializer`, which `Reader.query` answers with: the source is
 * fixed first, then the chain narrows it, and one terminal call consumes it.
 */
export class Query<DM extends GenericDataModel, T extends TableNamesInDataModel<DM>> {
  private bounds: Bound[] | undefined;
  private indexName: string | undefined;
  private indexFields: string[] = [];
  private consumed = false;
  private limitCount: number | undefined;
  private orderDir: "asc" | "desc" = "asc";
  private ordered = false;
  private readonly predicates: ((doc: StoredDoc) => boolean)[] = [];
  private searching: (SearchExpression & { index: string }) | undefined;
  /** Each result's score, as the search read it, by id. */
  private readonly scores = new Map<string, number>();

  constructor(
    private readonly store: RuntimeStorageReader,
    private readonly def: TableDef,
    private readonly overlay: () => QueryOverlay | undefined,
    private readonly tracker?: ReadTracker,
    private readonly view: "replicated" | "device" = "replicated",
    private readonly disclosure?: DisclosureMap,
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
    // The callback is typed by Convex's own filter builder; `Filter` answers the same calls.
    const expression = predicate(new Filter() as unknown as ConvexFilterBuilder<TableInfo<DM, T>>);
    query.predicates.push((doc) => truth(Expression.read(expression, doc)));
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
    for await (const batch of query.batches()) docs.push(...batch);
    // A plain index read is served from the store's frozen rows and shared as it is; staged rows
    // and a filtered result stay the handler's to change, and a guard hiding keys cannot freeze.
    if (query.activeOverlay() === undefined && !query.predicates.length && !query.hidden()) {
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
      query.store.capabilities?.hasExactBounds === true &&
      !query.predicates.length &&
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
    for await (const batch of query.batches()) n += batch.length;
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
    integer(options.numItems, "paginate", 1);
    const query = this.use();
    const orderFields = query.orderFields();
    const signature = query.signature();
    const start = PageCursor.read(options.cursor, signature);
    const key = `${signature}\0${options.cursor ?? ""}`;
    const endCursor = options.endCursor ?? query.tracker?.pinned?.(key) ?? null;
    const end = PageCursor.read(endCursor, signature);
    if (start?.end) {
      return {
        continueCursor: PageCursor.END,
        isDone: true,
        page: [],
        pageStatus: null,
        splitCursor: null,
      };
    }
    const after = start === undefined ? undefined : await query.standing(start, orderFields);
    const endKey =
      end === undefined || end.end ? undefined : await query.standing(end, orderFields);
    const batches =
      query.searching === undefined
        ? query.batches(after, options.numItems)
        : query.searchBatches(after, options.numItems, after === undefined);
    const page: StoredDoc[] = [];
    let exhausted = true;
    outer: for await (const batch of batches) {
      for (const doc of batch) {
        if (endKey !== undefined && query.compareKeys(query.key(doc, orderFields), endKey) > 0) {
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
    const last = page.at(-1);
    const read = { key, pinned: end !== undefined, fields: orderFields, signature };
    const continueCursor =
      endCursor !== null
        ? endCursor
        : exhausted || last === undefined
          ? PageCursor.END
          : PageCursor.encode(query.key(last, orderFields), orderFields, signature);
    const isDone = end === undefined ? exhausted : end.end && exhausted;
    query.tracker?.paged?.({ ...read, continueCursor, isDone });
    return {
      continueCursor,
      isDone,
      page: typed<DM, T>(page),
      pageStatus: null,
      splitCursor: null,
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
  private async *batches(
    after?: KeyTuple,
    limitHint?: number,
  ): AsyncGenerator<readonly StoredDoc[], void, undefined> {
    if (this.searching !== undefined) {
      yield* this.searchBatches(after, limitHint, true);
      return;
    }
    this.track();
    if (this.limitCount === 0) return;
    const orderFields = this.orderFields();
    const byOrder = (a: StoredDoc, b: StoredDoc): number =>
      this.compareKeys(this.key(a, orderFields), this.key(b, orderFields));
    const overlay = this.activeOverlay();
    const staged = overlay ? this.staged(overlay, orderFields, after) : undefined;
    let next = staged?.next().value;
    const slack = overlay?.shadows ?? 0;
    const hint = limitHint ?? this.limitCount;
    const firstPage =
      hint === undefined
        ? FIRST_PAGE
        : Math.min(
            Math.max(hint + slack + (after === undefined ? 0 : 1), MIN_PAGE),
            DEFAULT_READ_PAGE,
          );

    let emitted = 0;
    const limit = this.limitCount;
    const beyond = (doc: StoredDoc): boolean =>
      (after === undefined || this.compareKeys(this.key(doc, orderFields), after) > 0) &&
      this.predicates.every((predicate) => predicate(doc));
    const passes = (doc: StoredDoc): boolean => this.matchesBounds(doc) && beyond(doc);

    const { bounds, def } = this;
    const resumeAfterKey = after?.map((value) => column(value, "index key"));
    const pendingBound = boundsPending(bounds);
    // A store with exact bounds answers only rows its index holds within them, so its own rows
    // skip the check; a pending or undefined endpoint, and a row a draft or device field
    // rewrote, are checked.
    const exact = this.store.capabilities?.hasExactBounds === true && boundsExact(bounds);
    const hidden = this.hidden();
    const merge =
      this.disclosure === undefined
        ? undefined
        : disclosedFields(this.disclosure, def.name, this.mergeFields());
    let cursor: string | undefined;
    let pageSize = firstPage;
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
      const witnessed = pendingBound
        ? read.docs.filter((doc) => this.matchesBounds(doc))
        : read.docs;
      if (this.recordPage(read)) await this.recordRange(read, witnessed);
      const local =
        this.view === "device" && def.placement === "replicated" ? read.deviceFields : undefined;
      let page = read.docs;
      if (local !== undefined || hidden) {
        page = read.docs.map((doc) => shown(def, doc, local?.[doc._id], this.disclosure));
        if (!hidden) Value.freeze(page);
      }
      const stored = exact && page === read.docs ? beyond : passes;
      const out: StoredDoc[] = [];
      for (const doc of page) {
        for (; next !== undefined && byOrder(next, doc) < 0; next = staged?.next().value) {
          if (passes(next)) {
            out.push(Value.clone(next));
            if (limit !== undefined && ++emitted >= limit) {
              yield out;
              return;
            }
          }
        }
        if (overlay?.deleted.has(doc._id) || overlay?.has(doc._id)) continue;
        if (stored(doc)) {
          out.push(doc);
          if (limit !== undefined && ++emitted >= limit) {
            yield out;
            return;
          }
        }
      }
      if (out.length) yield out;
      if (read.cursor === null) break;
      cursor = read.cursor;
      pageSize = Math.min(pageSize * 2, DEFAULT_READ_PAGE);
    }

    const out: StoredDoc[] = [];
    for (; next !== undefined; next = staged?.next().value) {
      if (passes(next)) {
        out.push(Value.clone(next));
        if (limit !== undefined && ++emitted >= limit) break;
      }
    }
    if (out.length) yield out;
  }

  /**
   * A search's rows in relevance order past `after`, a page of ranked results at a time, with the
   * mutation's staged rows of the table laid over the store's. A read from the start (`capped`)
   * that asks past the 1024th ranked result fails, as Convex's does; a page past a cursor ends at
   * the last of them.
   */
  private async *searchBatches(
    after: KeyTuple | undefined,
    limitHint: number | undefined,
    capped: boolean,
  ): AsyncGenerator<readonly StoredDoc[], void, undefined> {
    const search = this.searching;
    const reader = this.store.doc.search;
    if (search === undefined) return;
    if (reader === undefined)
      throw new EmbeddedUnsupportedError("this store cannot answer a search query");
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
    const hidden = this.hidden();
    const merge =
      this.disclosure === undefined
        ? undefined
        : disclosedFields(this.disclosure, this.def.name, this.mergeFields());
    const limit = this.limitCount;
    let emitted = 0;
    let at: SearchKey | undefined =
      after === undefined
        ? undefined
        : { score: Number(after[0]), creationTime: Number(after[1]), id: String(after[2]) };
    let pageSize = Math.min(Math.max(limitHint ?? limit ?? FIRST_PAGE, MIN_PAGE), SEARCH_RESULTS);
    for (;;) {
      const read = await reader.read({
        table: this.def.name,
        index: search.index,
        query: search.query,
        filters: search.filters,
        limit: pageSize,
        staged,
        deleted,
        ...(at === undefined ? {} : { after: at }),
        ...(merge === undefined ? {} : { merge }),
      });
      const local =
        this.view === "device" && this.def.placement === "replicated"
          ? read.page.deviceFields
          : undefined;
      const out: StoredDoc[] = [];
      const docs = read.page.docs.values();
      for (const [index, id] of read.ids.entries()) {
        const stored = staging.get(id) ?? docs.next().value;
        if (stored === undefined)
          throw new EmbeddedInvariantError(`search result ${id} has no document`);
        this.tracker?.doc?.(this.def.name, stored._id);
        const doc =
          local !== undefined || hidden
            ? shown(this.def, stored, local?.[stored._id], this.disclosure)
            : stored;
        const score = read.scores[index] ?? 0;
        this.scores.set(doc._id, score);
        at = { score, creationTime: doc._creationTime, id: doc._id };
        if (!this.predicates.every((predicate) => predicate(doc))) continue;
        out.push(doc);
        if (limit !== undefined && ++emitted >= limit) {
          yield out;
          return;
        }
      }
      if (out.length) yield out;
      if (!read.more) {
        if (capped && read.capped) {
          throw new EmbeddedInvalidArgumentError(
            `Search query scanned too many documents (fetched ${SEARCH_RESULTS}). Consider using a smaller limit, paginating the query, or using a filter field to limit the number of documents pulled from the search index.`,
          );
        }
        return;
      }
      pageSize = Math.min(pageSize * 2, SEARCH_RESULTS);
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

  private mergeFields(): string[] {
    return (this.def.mergeFields ?? []).map(({ field }) => field);
  }

  /** Whether the function's disclosure withholds a merge field of this table. */
  private hidden(): boolean {
    const all = this.mergeFields();
    return hidesMergeFields(all, disclosedFields(this.disclosure, this.def.name, all));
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
    const row = await this.store.doc.read(this.def.name, rowId);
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

  private readRange(): ReadRange | undefined {
    const { bounds, indexFields: fields } = this;
    if (this.indexName === undefined) return undefined;
    const range: ReadRange = {
      table: this.def.name,
      index: this.indexName,
      equality: [],
      order: this.orderDir,
      ...(this.limitCount === undefined ? {} : { limit: this.limitCount }),
    };
    const wire = (field: string, value: ColValue, inclusive: boolean): ReadBound =>
      typeof value === "object" && value !== null
        ? { field, value: convexToJson(MAX_COMMIT_TS), inclusive, commitTs: true }
        : { field, value: convexToJson(value ?? null), inclusive };
    for (const [index, bound] of (bounds ?? []).entries()) {
      if (bound.kind !== "eq") break;
      const { inclusive: _inclusive, ...equality } = wire(fields[index] ?? "", bound.value, true);
      range.equality.push(equality);
    }
    const last = bounds?.[bounds.length - 1];
    if (last?.kind === "range") {
      const field = fields[(bounds?.length ?? 1) - 1] ?? "";
      if (last.lower !== undefined) {
        range.lower = wire(field, column(last.lower, "index key"), last.lowerInclusive ?? true);
      }
      if (last.upper !== undefined) {
        range.upper = wire(field, column(last.upper, "index key"), last.upperInclusive ?? true);
      }
    }
    return range;
  }

  /** Records a page's reads with the tracker; whether a range read also needs recording. */
  private recordPage(page: DocPage): boolean {
    for (const doc of page.docs) this.tracker?.doc?.(this.def.name, doc._id);
    this.tracker?.authority?.readRange(this.indexName !== undefined);
    return this.tracker?.range !== undefined;
  }

  private async recordRange(page: DocPage, witnessed: readonly StoredDoc[]): Promise<void> {
    if (this.tracker?.range === undefined) return;
    const range = this.readRange();
    if (range === undefined) return;
    const ids = witnessed.map((doc) => doc._id);
    const allFields = this.mergeFields();
    const memberHashes = await Promise.all(
      witnessed.map((member) => hashDocument(member, allFields)),
    );
    let version = 0;
    for (const doc of witnessed) {
      const seq = page.versions?.[doc._id];
      if (typeof seq === "number" && seq > version) version = seq;
    }
    this.tracker.range(
      range,
      ids,
      memberHashes,
      await hashValue(ids.map((id, index) => ({ id, hash: memberHashes[index] }))),
      version,
    );
  }

  // An index-bounded read is tracked by its bounds so a later write invalidates the watcher only
  // when the written row can fall inside them; anything else reads the table wholesale.
  private track(): void {
    if (this.tracker === undefined) return;
    if (this.tracker.scan === undefined || this.indexName === undefined || !this.bounds?.length) {
      this.tracker.table(this.def.name);
      return;
    }
    const [first] = this.bounds;
    const field = this.indexFields[0];
    this.tracker.scan(
      this.def.name,
      (doc) => this.matchesBounds(doc),
      first?.kind === "eq" && field !== undefined ? { field, value: first.value } : undefined,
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

/** The stored row as the function sees it: device fields laid over, undisclosed fields hidden. */
export function shown(
  def: TableDef,
  stored: StoredDoc,
  fields: Record<string, unknown> | undefined,
  disclosure: DisclosureMap | undefined,
): StoredDoc {
  const all = (def.mergeFields ?? []).map(({ field }) => field);
  const selected = disclosedFields(disclosure, def.name, all);
  const local = omitHiddenFields(fields, all, selected);
  // A guard that filters keys cannot wrap a frozen stored row, so it wraps a copy instead.
  const doc: StoredDoc =
    local === undefined && !hidesMergeFields(all, selected) ? stored : { ...stored, ...local };
  return guardDisclosure(def.name, doc, all, selected);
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
  ) {}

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
    const { f: fields, k: keys, u: missing, q: query } = parsed;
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
    return this.text === PageCursor.END;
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

/** A filter term evaluated against each row; a value that is not one stands for itself. */
class Expression<T> {
  constructor(readonly at: (doc: StoredDoc) => T) {}

  static read(value: unknown, doc: StoredDoc): unknown {
    return value instanceof Expression ? value.at(doc) : value;
  }
}

type Comparison = "eq" | "neq" | RangeType;
type Arithmetic = "add" | "sub" | "mul" | "div" | "mod";

/** The receiver of a `filter` callback, answering Convex's filter-builder calls with expressions. */
class Filter {
  readonly eq = (l: unknown, r: unknown): Expression<boolean> => this.compare("eq", l, r);
  readonly neq = (l: unknown, r: unknown): Expression<boolean> => this.compare("neq", l, r);
  readonly lt = (l: unknown, r: unknown): Expression<boolean> => this.compare("lt", l, r);
  readonly lte = (l: unknown, r: unknown): Expression<boolean> => this.compare("lte", l, r);
  readonly gt = (l: unknown, r: unknown): Expression<boolean> => this.compare("gt", l, r);
  readonly gte = (l: unknown, r: unknown): Expression<boolean> => this.compare("gte", l, r);
  readonly add = (l: unknown, r: unknown): Expression<unknown> => this.arithmetic("add", l, r);
  readonly sub = (l: unknown, r: unknown): Expression<unknown> => this.arithmetic("sub", l, r);
  readonly mul = (l: unknown, r: unknown): Expression<unknown> => this.arithmetic("mul", l, r);
  readonly div = (l: unknown, r: unknown): Expression<unknown> => this.arithmetic("div", l, r);
  readonly mod = (l: unknown, r: unknown): Expression<unknown> => this.arithmetic("mod", l, r);

  neg(x: unknown): Expression<unknown> {
    return new Expression((doc) => {
      const value = Expression.read(x, doc);
      if (typeof value === "number" || typeof value === "bigint") return -value;
      throw new EmbeddedInvalidArgumentError("filter neg: value must be numeric");
    });
  }

  not(x: unknown): Expression<boolean> {
    return new Expression((doc) => !truth(Expression.read(x, doc)));
  }

  and(...terms: unknown[]): Expression<boolean> {
    return new Expression((doc) => terms.every((term) => truth(Expression.read(term, doc))));
  }

  or(...terms: unknown[]): Expression<boolean> {
    return new Expression((doc) => terms.some((term) => truth(Expression.read(term, doc))));
  }

  field(fieldPath: string): Expression<unknown> {
    return new Expression((doc) => fieldValue(doc, fieldPath));
  }

  private compare(op: Comparison, l: unknown, r: unknown): Expression<boolean> {
    return new Expression((doc) =>
      COMPARED[op](Value.compare(Expression.read(l, doc), Expression.read(r, doc))),
    );
  }

  private arithmetic(op: Arithmetic, l: unknown, r: unknown): Expression<unknown> {
    return new Expression((doc) => numeric(op, Expression.read(l, doc), Expression.read(r, doc)));
  }
}

const COMPARED: Record<Comparison, (c: number) => boolean> = {
  eq: (c) => c === 0,
  neq: (c) => c !== 0,
  lt: (c) => c < 0,
  lte: (c) => c <= 0,
  gt: (c) => c > 0,
  gte: (c) => c >= 0,
};

function numeric(op: Arithmetic, l: unknown, r: unknown): unknown {
  if (typeof l === "bigint" && typeof r === "bigint") return arithmetic(op, l, r);
  if (typeof l === "number" && typeof r === "number") return arithmetic(op, l, r);
  throw new EmbeddedInvalidArgumentError(`filter ${op}: values must have the same numeric type`);
}

function arithmetic<N extends number | bigint>(op: Arithmetic, l: N, r: N): N;
function arithmetic(op: Arithmetic, l: number, r: number): number {
  switch (op) {
    case "add":
      return l + r;
    case "sub":
      return l - r;
    case "mul":
      return l * r;
    case "div":
      return l / r;
    case "mod":
      return l % r;
  }
}

function truth(value: unknown): boolean {
  if (typeof value !== "boolean")
    throw new EmbeddedInvalidArgumentError("filter expression must evaluate to a boolean");
  return value;
}
