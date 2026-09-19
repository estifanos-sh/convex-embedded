import type {
  DocumentByName as Doc,
  FilterBuilder as ConvexFilterBuilder,
  GenericDataModel,
  IndexNames,
  IndexRange as ConvexIndexRange,
  IndexRangeBuilder as ConvexIndexRangeBuilder,
  NamedIndex,
  NamedTableInfo,
  Query as ConvexQuery,
  TableNamesInDataModel,
} from "convex/server";
import { convexToJson, jsonToConvex } from "convex/values";
import type { JSONValue, Value } from "convex/values";
import {
  DEFAULT_READ_PAGE,
  type Bound,
  type ColValue,
  type DocPage,
  PENDING_COMMIT_TS,
  type RuntimeStorageReader,
  type TableDef,
} from "../storage/types";
import { hashDocument, hashValue } from "../lib/hash";
import {
  disclosedFields,
  guardDisclosure,
  hidesMergeFields,
  omitHiddenFields,
} from "../schema/disclosure";
import type { ReadAuthority } from "./cache";
import { compare as compareConvex, equals as equalsConvex, freezeChecked } from "./codec";
import { compileFieldPath, readFieldPath, type RawDoc } from "./doc";
import { commitTsPlaceholder } from "./pending";

export interface ReadBound {
  field: string;
  value: JSONValue;
  inclusive: boolean;
  commitTs?: true;
}

export interface ReadEquality {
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
      contentHash: string;
      merge: Array<{
        field: string;
        epoch: number;
        cursor?: string;
      }>;
    }
  | {
      table: string;
      index: string;
      order: "asc" | "desc";
      equality: ReadEquality[];
      limit?: number;
      lower?: ReadBound;
      upper?: ReadBound;
      members: string[];
      memberHashes: string[];
      membersHash: string;
      version: number;
    };

export interface ReadTracker {
  doc?(table: string, id: string): void;
  table(table: string): void;
  scan?(table: string, match: (doc: RawDoc) => boolean): void;
  range?(
    range: ReadRange,
    members: string[],
    memberHashes: string[],
    membersHash: string,
    version: number,
  ): void;
  point?(base: Extract<BaseVersion, { id: string }>): void;
  authority?: ReadAuthority;
}

export interface QueryOverlay {
  staged: readonly RawDoc[];
  deleted: ReadonlySet<string>;
}

type FilterPredicate<DM extends GenericDataModel, T extends TableNamesInDataModel<DM>> = Parameters<
  ConvexQuery<NamedTableInfo<DM, T>>["filter"]
>[0];

export type IndexRange<
  DM extends GenericDataModel,
  T extends TableNamesInDataModel<DM>,
  I extends IndexNames<NamedTableInfo<DM, T>>,
> = ConvexIndexRangeBuilder<Doc<DM, T>, NamedIndex<NamedTableInfo<DM, T>, I>>;

interface RuntimeExpression<T> {
  readonly kind: "expression";
  eval(doc: RawDoc): T;
}

export interface OrderedQuery<DM extends GenericDataModel, T extends TableNamesInDataModel<DM>> {
  filter(predicate: FilterPredicate<DM, T>): OrderedQuery<DM, T>;
  limit(n: number): OrderedQuery<DM, T>;
  paginate(options: PaginationOptions): Promise<PaginationResult<Doc<DM, T>>>;
  take(n: number): Promise<Doc<DM, T>[]>;
  collect(): Promise<Doc<DM, T>[]>;
  first(): Promise<Doc<DM, T> | null>;
  unique(): Promise<Doc<DM, T> | null>;
  [Symbol.asyncIterator](): AsyncIterator<Doc<DM, T>>;
}

export interface Query<
  DM extends GenericDataModel,
  T extends TableNamesInDataModel<DM>,
> extends OrderedQuery<DM, T> {
  count(): Promise<number>;
  fullTableScan(): Query<DM, T>;
  withIndex<I extends IndexNames<NamedTableInfo<DM, T>>>(
    index: I,
    range?: (q: IndexRange<DM, T, I>) => ConvexIndexRange,
  ): Query<DM, T>;
  order(dir: "asc" | "desc"): OrderedQuery<DM, T>;
  filter(predicate: FilterPredicate<DM, T>): Query<DM, T>;
}

interface FieldRange {
  lower?: ColValue;
  lowerInclusive?: boolean;
  upper?: ColValue;
  upperInclusive?: boolean;
}

type RangeExpression =
  | { type: "eq"; field: string; value: ColValue }
  | { type: "gt"; field: string; value: ColValue }
  | { type: "gte"; field: string; value: ColValue }
  | { type: "lt"; field: string; value: ColValue }
  | { type: "lte"; field: string; value: ColValue };

class Bounds {
  private consumed = false;

  constructor(private readonly expressions: readonly RangeExpression[] = []) {}

  eq(field: string, value: ColValue): Bounds {
    return this.next({ type: "eq", field, value: toColValue(value) });
  }

  gt(field: string, value: ColValue): Bounds {
    return this.next({ type: "gt", field, value: toColValue(value) });
  }

  gte(field: string, value: ColValue): Bounds {
    return this.next({ type: "gte", field, value: toColValue(value) });
  }

  lt(field: string, value: ColValue): Bounds {
    return this.next({ type: "lt", field, value: toColValue(value) });
  }

  lte(field: string, value: ColValue): Bounds {
    return this.next({ type: "lte", field, value: toColValue(value) });
  }

  export(): readonly RangeExpression[] {
    this.consume();
    return this.expressions;
  }

  private next(expression: RangeExpression): Bounds {
    this.consume();
    return new Bounds([...this.expressions, expression]);
  }

  private consume(): void {
    if (this.consumed) {
      throw new Error(
        "IndexRangeBuilder has already been used! Chain your method calls like `q => q.eq(...).eq(...)`. See https://docs.convex.dev/using/indexes",
      );
    }
    this.consumed = true;
  }
}

interface QueryPlan {
  bounds?: readonly RangeExpression[];
  indexName?: string;
  initializer?: boolean;
  limit?: number;
  orderSet?: boolean;
  orderDir?: "asc" | "desc";
  predicates?: readonly ((doc: RawDoc) => boolean)[];
}

interface PaginationOptions {
  cursor: string | null;
  endCursor?: string | null;
  numItems: number;
}

interface PaginationResult<T> {
  continueCursor: string;
  isDone: boolean;
  page: T[];
  pageStatus?: "SplitRecommended" | "SplitRequired" | null;
  splitCursor?: string | null;
}

interface OrderField {
  field: string;
  segments: readonly string[];
}

type KeyTuple = readonly unknown[];

const FIRST_PAGE = 64;
const MAX_COMMIT_TS = (1n << 63n) - 1n;

/** A key tuple entry as a column value; anything that cannot be one is a corrupt key. */
function column(value: unknown): ColValue {
  if (value === undefined || value === null) return value;
  if (value === PENDING_COMMIT_TS) return PENDING_COMMIT_TS;
  switch (typeof value) {
    case "string":
    case "number":
    case "bigint":
    case "boolean":
      return value;
    default:
      throw new Error("index key holds a value no column can hold");
  }
}
const MIN_PAGE = 16;

export class QueryBuilder<
  DM extends GenericDataModel,
  T extends TableNamesInDataModel<DM>,
> implements Query<DM, T> {
  private readonly bounds: readonly RangeExpression[] | undefined;
  private consumed = false;
  private readonly indexName: string | undefined;
  private readonly initializer: boolean;
  private readonly limitCount: number | undefined;
  private readonly orderDir: "asc" | "desc";
  private readonly orderSet: boolean;
  private readonly predicates: readonly ((doc: RawDoc) => boolean)[];
  private readonly matchers: readonly {
    expression: RangeExpression;
    segments: readonly string[];
  }[];

  constructor(
    private readonly store: RuntimeStorageReader,
    private readonly def: TableDef,
    private readonly overlay?: () => QueryOverlay,
    private readonly tracker?: ReadTracker,
    plan: QueryPlan = {},
    private readonly view: "replicated" | "device" = "replicated",
    private readonly disclosure?: Readonly<Record<string, readonly string[]>>,
  ) {
    this.bounds = plan.bounds;
    this.indexName = plan.indexName;
    this.initializer = plan.initializer ?? true;
    this.limitCount = plan.limit;
    this.orderDir = plan.orderDir ?? "asc";
    this.orderSet = plan.orderSet ?? false;
    this.predicates = plan.predicates ?? [];
    this.matchers = (plan.bounds ?? []).map((expression) => ({
      expression,
      segments: compileFieldPath(expression.field),
    }));
  }

  fullTableScan(): Query<DM, T> {
    if (!this.initializer) {
      throw new Error("fullTableScan can only be called on a table query initializer.");
    }
    return this.withPlan({ bounds: undefined, indexName: undefined });
  }

  withIndex<I extends IndexNames<NamedTableInfo<DM, T>>>(
    index: I,
    range?: (q: IndexRange<DM, T, I>) => ConvexIndexRange,
  ): Query<DM, T> {
    if (!this.initializer) {
      throw new Error("withIndex can only be called on a table query initializer.");
    }
    if (!this.def.indexes.some((i) => i.name === index)) {
      throw new Error(`unknown index ${String(index)} on table ${this.def.name}`);
    }
    let bounds: readonly RangeExpression[] | undefined;
    if (range) {
      const builder = range(new Bounds() as unknown as IndexRange<DM, T, I>);
      if (!(builder instanceof Bounds)) {
        throw new Error("Index range callback must return a range builder.");
      }
      bounds = builder.export();
    }
    return this.withPlan({ bounds, indexName: String(index) });
  }

  order(dir: "asc" | "desc"): OrderedQuery<DM, T> {
    const query = this.consumeForUse();
    if (query.orderSet) throw new Error("order can only be specified once");
    return query.withPlan({ orderDir: dir, orderSet: true });
  }

  filter(predicate: FilterPredicate<DM, T>): Query<DM, T> {
    const query = this.consumeForUse();
    const expr = predicate(createFilterBuilder<DM, T>());
    return query.withPlan({
      predicates: [...query.predicates, (doc) => asBoolean(evalExpression(expr, doc))],
    });
  }

  take(n: number): Promise<Doc<DM, T>[]> {
    validateNonNegativeInteger(n, "take");
    if (n === 0) return Promise.resolve([]);
    const query = this.consumeForUse().withPlan({ limit: n });
    return query.collect();
  }

  async collect(): Promise<Doc<DM, T>[]> {
    return typed<DM, T>(await this.consumeForUse().rows());
  }

  // Every stored row passed schema validation on write, so a raw row is the table's document.
  private async rows(): Promise<RawDoc[]> {
    const overlay = this.activeOverlay();
    const bounds = this.buildBounds();
    if (this.canUseDirectStorage(bounds, overlay))
      return this.collectDirect(bounds, this.limitCount);
    const docs: RawDoc[] = [];
    for await (const batch of this.batches(undefined, undefined, overlay, bounds)) {
      for (const doc of batch) docs.push(doc);
    }
    return docs;
  }

  async count(): Promise<number> {
    const query = this.consumeForUse();
    query.tracker?.table(query.def.name);
    query.tracker?.authority?.readCount();
    const bounds = query.buildBounds();
    const overlay = query.activeOverlay();
    if (query.hasExactStorageBounds(bounds)) {
      if (!overlay) {
        const pushed = await query.store.doc.count.read({
          table: query.def.name,
          index: query.indexName,
          bounds,
        });
        if (pushed !== null) return pushed;
      } else {
        return query.countWithOverlay(bounds, overlay);
      }
    }
    let n = 0;
    for await (const batch of query.batches()) n += batch.length;
    return n;
  }

  async first(): Promise<Doc<DM, T> | null> {
    const [first] = typed<DM, T>(await this.consumeForUse().withPlan({ limit: 1 }).rows());
    return first ?? null;
  }

  async unique(): Promise<Doc<DM, T> | null> {
    const [first, second] = await this.take(2);
    if (second !== undefined) {
      throw new Error(
        `unique() query returned more than one result from table ${this.def.name}:\n [${first?._id}, ${second._id}, ...]`,
      );
    }
    return first ?? null;
  }

  limit(n: number): OrderedQuery<DM, T> {
    validateNonNegativeInteger(n, "limit");
    const query = this.consumeForUse();
    return query.withPlan({
      limit: query.limitCount === undefined ? n : Math.min(query.limitCount, n),
    });
  }

  async paginate(options: PaginationOptions): Promise<PaginationResult<Doc<DM, T>>> {
    validatePositiveInteger(options.numItems, "paginate");
    const query = this.consumeForUse();
    const orderFields = query.orderFields();
    const after = decodePageCursor(options.cursor);
    const end =
      options.endCursor === null || options.endCursor === undefined
        ? undefined
        : decodePageCursor(options.endCursor);

    if (after === END) {
      return {
        continueCursor: PAGE_CURSOR_END,
        isDone: true,
        page: [],
        pageStatus: null,
        splitCursor: null,
      };
    }

    const page: RawDoc[] = [];
    let lastKey: KeyTuple | undefined;
    let exhausted = true;
    outer: for await (const batch of query.batches(after, options.numItems)) {
      for (const doc of batch) {
        const key = query.keyOf(doc, orderFields);
        if (end !== undefined && end !== END && query.compareKeys(key, end) > 0) {
          exhausted = false;
          break outer;
        }
        page.push(doc);
        lastKey = key;
        if (end === undefined && page.length >= options.numItems) {
          exhausted = false;
          break outer;
        }
      }
    }

    if (end !== undefined) {
      return {
        continueCursor: options.endCursor ?? PAGE_CURSOR_END,
        isDone: end === END && exhausted,
        page: typed<DM, T>(page),
        pageStatus: null,
        splitCursor: null,
      };
    }
    return {
      continueCursor:
        exhausted || lastKey === undefined
          ? PAGE_CURSOR_END
          : encodePageCursor(lastKey, orderFields),
      isDone: exhausted,
      page: typed<DM, T>(page),
      pageStatus: null,
      splitCursor: null,
    };
  }

  [Symbol.asyncIterator](): AsyncIterator<Doc<DM, T>> {
    return this.consumeForUse().docs() as AsyncIterator<unknown> as AsyncIterator<Doc<DM, T>>;
  }

  private async *docs(
    after?: KeyTuple,
    limitHint?: number,
  ): AsyncGenerator<RawDoc, void, undefined> {
    for await (const batch of this.batches(after, limitHint)) yield* batch;
  }

  private async *batches(
    after?: KeyTuple,
    limitHint?: number,
    overlayArg?: QueryOverlay,
    boundsArg?: Bound[],
  ): AsyncGenerator<readonly RawDoc[], void, undefined> {
    this.track();
    if (this.limitCount === 0) return;
    const orderFields = this.orderFields();
    const byOrder = (a: RawDoc, b: RawDoc): number => this.compareDocs(a, b, orderFields);
    const overlay = overlayArg ?? this.activeOverlay();
    const deleted = overlay?.deleted;
    const overridden = overlay ? new Set(overlay.staged.map((d) => d._id)) : undefined;
    const staged =
      overlay && overlay.staged.length
        ? overlay.staged
            .filter((d) => !overlay.deleted.has(d._id) && this.matchesBounds(d))
            .sort(byOrder)
        : [];
    const slack = overlay ? overlay.deleted.size + overlay.staged.length : 0;
    const hint = limitHint ?? this.limitCount;
    const firstPage =
      hint === undefined
        ? FIRST_PAGE
        : Math.min(Math.max(hint + slack + 1, MIN_PAGE), DEFAULT_READ_PAGE);

    let emitted = 0;
    let stagedIndex = 0;
    const limit = this.limitCount;
    const last = after?.at(-1);
    const afterId = typeof last === "string" ? last : undefined;
    const passes = (doc: RawDoc): boolean =>
      this.matchesBounds(doc) &&
      doc._id !== afterId &&
      (after === undefined || this.compareKeys(this.keyOf(doc, orderFields), after) > 0) &&
      this.predicates.every((predicate) => predicate(doc));

    const bounds = boundsArg ?? this.buildBounds();
    for await (const page of this.pages(firstPage, after, bounds)) {
      const out: RawDoc[] = [];
      for (const doc of page) {
        while (stagedIndex < staged.length && byOrder(staged[stagedIndex]!, doc) < 0) {
          const next = staged[stagedIndex++]!;
          if (passes(next)) {
            out.push(next);
            if (limit !== undefined && ++emitted >= limit) {
              yield out;
              return;
            }
          }
        }
        if (deleted?.has(doc._id) || overridden?.has(doc._id)) continue;
        if (passes(doc)) {
          out.push(doc);
          if (limit !== undefined && ++emitted >= limit) {
            yield out;
            return;
          }
        }
      }
      if (out.length) yield out;
    }

    const out: RawDoc[] = [];
    while (stagedIndex < staged.length) {
      const next = staged[stagedIndex++]!;
      if (passes(next)) {
        out.push(next);
        if (limit !== undefined && ++emitted >= limit) break;
      }
    }
    if (out.length) yield out;
  }

  private async *pages(
    firstPage: number,
    after: KeyTuple | undefined,
    bounds: Bound[] | undefined = this.buildBounds(),
  ): AsyncGenerator<readonly RawDoc[], void, undefined> {
    const resumeAfterKey = after?.map(column);
    const hasPendingBound = boundsHavePendingCommitTs(bounds);
    let cursor: string | undefined;
    let pageSize = firstPage;
    while (true) {
      const page = await this.store.doc.page.read({
        table: this.def.name,
        index: this.indexName,
        bounds,
        order: this.orderDir,
        pageSize,
        cursor,
        resumeAfterKey: cursor === undefined ? resumeAfterKey : undefined,
        merge: this.disclosedMergeFields(),
      });
      const witnessed = hasPendingBound
        ? page.docs.filter((doc) => this.matchesBounds(doc))
        : page.docs;
      await this.recordPage(bounds, page, witnessed);
      const docs = this.deviceDocs(page.docs, page.deviceFields);
      if (docs.length) yield docs;
      if (page.cursor === null) return;
      cursor = page.cursor;
      pageSize = Math.min(pageSize * 2, DEFAULT_READ_PAGE);
    }
  }

  private async collectDirect(
    bounds: Bound[] | undefined,
    limit: number | undefined,
  ): Promise<RawDoc[]> {
    this.track();
    if (limit === 0) return [];
    if (limit !== undefined && limit <= DEFAULT_READ_PAGE) {
      const page = await this.store.doc.page.read({
        table: this.def.name,
        index: this.indexName,
        bounds,
        order: this.orderDir,
        pageSize: limit,
        merge: this.disclosedMergeFields(),
      });
      await this.recordPage(bounds, page);
      return this.deviceDocs(page.docs, page.deviceFields);
    }
    const docs: RawDoc[] = [];
    let cursor: string | undefined;
    do {
      const remaining = limit === undefined ? DEFAULT_READ_PAGE : limit - docs.length;
      if (remaining <= 0) break;
      const page = await this.store.doc.page.read({
        table: this.def.name,
        index: this.indexName,
        bounds,
        order: this.orderDir,
        pageSize: Math.min(remaining, DEFAULT_READ_PAGE),
        cursor,
        merge: this.disclosedMergeFields(),
      });
      await this.recordPage(bounds, page);
      docs.push(...this.deviceDocs(page.docs, page.deviceFields));
      cursor = page.cursor ?? undefined;
    } while (cursor !== undefined);
    freezeChecked(docs);
    return docs;
  }

  private hasExactStorageBounds(bounds: Bound[] | undefined): boolean {
    return (
      this.store.capabilities?.hasExactBounds === true &&
      !this.predicates.length &&
      boundsAreExact(bounds)
    );
  }

  private canUseDirectStorage(
    bounds: Bound[] | undefined,
    overlay: QueryOverlay | undefined,
  ): boolean {
    return !overlay && this.hasExactStorageBounds(bounds);
  }

  private disclosedMergeFields(): string[] | undefined {
    if (this.disclosure === undefined) return undefined;
    const all = (this.def.mergeFields ?? []).map(({ field }) => field);
    return disclosedFields(this.disclosure, this.def.name, all);
  }

  private deviceDocs(
    docs: RawDoc[],
    fields: Record<string, Record<string, unknown>> | undefined,
  ): RawDoc[] {
    const all = (this.def.mergeFields ?? []).map(({ field }) => field);
    const selected = disclosedFields(this.disclosure, this.def.name, all);
    const hidden = hidesMergeFields(all, selected);
    const overlay =
      this.view === "device" && this.def.placement === "replicated" ? fields : undefined;
    if (overlay === undefined && !hidden) return docs;
    const projected = docs.map((doc) => {
      const local =
        overlay === undefined ? undefined : omitHiddenFields(overlay[doc._id], all, selected);
      // A guard that filters keys cannot wrap a frozen stored row, so it wraps a copy instead.
      const withFields = local === undefined && !hidden ? doc : { ...doc, ...local };
      return guardDisclosure(this.def.name, withFields, all, selected) as RawDoc;
    });
    if (!hidden) freezeChecked(projected);
    return projected;
  }

  private activeOverlay(): QueryOverlay | undefined {
    const overlay = this.overlay?.();
    return overlay && (overlay.staged.length || overlay.deleted.size) ? overlay : undefined;
  }

  private async countWithOverlay(
    bounds: Bound[] | undefined,
    overlay: QueryOverlay,
  ): Promise<number> {
    const overridden = new Set(overlay.staged.map((d) => d._id));
    let n = overlay.staged.filter(
      (d) => !overlay.deleted.has(d._id) && this.matchesBounds(d),
    ).length;
    let cursor: string | undefined;
    do {
      const page = await this.store.key.page.read({
        table: this.def.name,
        index: this.indexName,
        bounds,
        order: this.orderDir,
        cursor,
      });
      for (const id of page.ids) {
        if (!overlay.deleted.has(id) && !overridden.has(id)) n += 1;
      }
      cursor = page.cursor ?? undefined;
    } while (cursor !== undefined);
    return n;
  }

  private orderFields(): OrderField[] {
    const fields = unique([...this.indexFields(), "_creationTime", "_id"]);
    return fields.map((field) => ({ field, segments: compileFieldPath(field) }));
  }

  private keyOf(doc: RawDoc, orderFields: readonly OrderField[]): KeyTuple {
    return orderFields.map((key) => docValue(doc, key));
  }

  private compareKeys(a: KeyTuple, b: KeyTuple): number {
    for (let i = 0; i < a.length; i += 1) {
      const c = compareConvex(a[i], b[i]);
      if (c !== 0) return this.orderDir === "desc" ? -c : c;
    }
    return 0;
  }

  private compareDocs(a: RawDoc, b: RawDoc, orderFields: readonly OrderField[]): number {
    for (const key of orderFields) {
      const c = compareConvex(docValue(a, key), docValue(b, key));
      if (c !== 0) return this.orderDir === "desc" ? -c : c;
    }
    return 0;
  }

  private indexFields(): string[] {
    if (!this.indexName) return [];
    return this.def.indexes.find((i) => i.name === this.indexName)?.fields ?? [];
  }

  private wireBound(field: string, value: ColValue, inclusive: boolean): ReadBound | undefined {
    if (value === undefined) return undefined;
    if (typeof value === "object" && value !== null) {
      return { field, value: convexToJson(MAX_COMMIT_TS), inclusive, commitTs: true };
    }
    return { field, value: convexToJson(value), inclusive };
  }

  private readRangeOf(bounds: Bound[] | undefined): ReadRange | undefined {
    if (this.indexName === undefined) return undefined;
    const range: ReadRange = {
      table: this.def.name,
      index: this.indexName,
      equality: [],
      order: this.orderDir,
      ...(this.limitCount === undefined ? {} : { limit: this.limitCount }),
    };
    const fields = this.indexFields();
    for (const [index, bound] of (bounds ?? []).entries()) {
      if (bound.kind !== "eq") break;
      const field = fields[index] ?? "";
      const value = column(bound.value);
      range.equality.push(
        typeof value === "object" && value !== null
          ? { field, value: convexToJson(MAX_COMMIT_TS), commitTs: true }
          : { field, value: convexToJson(value ?? null) },
      );
    }
    const last = bounds?.[bounds.length - 1];
    if (last?.kind === "range") {
      const field = fields[(bounds?.length ?? 1) - 1] ?? "";
      const lower = this.wireBound(field, column(last.lower), last.lowerInclusive ?? true);
      const upper = this.wireBound(field, column(last.upper), last.upperInclusive ?? true);
      if (lower !== undefined) range.lower = lower;
      if (upper !== undefined) range.upper = upper;
    }
    return range;
  }

  private async captureRange(
    bounds: Bound[] | undefined,
    members: readonly RawDoc[],
    versions: Record<string, number> | undefined,
  ): Promise<void> {
    if (this.tracker?.range === undefined) return;
    const range = this.readRangeOf(bounds);
    if (range === undefined) return;
    const ids = members.map((doc) => doc._id);
    const allFields = (this.def.mergeFields ?? []).map(({ field }) => field);
    const memberHashes = await Promise.all(
      members.map((member) => hashDocument(member, allFields)),
    );
    this.tracker.range(
      range,
      ids,
      memberHashes,
      await hashValue(ids.map((id, index) => ({ id, hash: memberHashes[index] }))),
      readVersion(members, versions),
    );
  }

  private async recordPage(
    bounds: Bound[] | undefined,
    page: DocPage,
    witnessed: readonly RawDoc[] = page.docs,
  ): Promise<void> {
    for (const doc of page.docs) this.tracker?.doc?.(this.def.name, doc._id);
    this.tracker?.authority?.readRange(this.indexName !== undefined);
    await this.captureRange(bounds, witnessed, page.versions);
  }

  private buildBounds(): Bound[] | undefined {
    if (!this.bounds?.length || !this.indexName) return undefined;
    const index = this.def.indexes.find((i) => i.name === this.indexName);
    if (!index) return undefined;
    const out: Bound[] = [];
    let expressionIndex = 0;
    for (const field of index.fields) {
      const expression = this.bounds[expressionIndex];
      if (!expression) break;
      if (expression.field !== field) {
        throw new Error(
          `index range field ${expression.field} does not match index field ${field}`,
        );
      }
      if (expression.type === "eq") {
        out.push({ kind: "eq", value: expression.value });
        expressionIndex++;
      } else {
        const range: FieldRange = {};
        let hasLower = false;
        let hasUpper = false;
        while (this.bounds[expressionIndex]?.field === field) {
          const current = this.bounds[expressionIndex]!;
          switch (current.type) {
            case "gt":
            case "gte":
              if (hasLower) throw new Error(`duplicate lower bound on ${field}`);
              hasLower = true;
              range.lower = current.value;
              range.lowerInclusive = current.type === "gte";
              break;
            case "lt":
            case "lte":
              if (hasUpper) throw new Error(`duplicate upper bound on ${field}`);
              hasUpper = true;
              range.upper = current.value;
              range.upperInclusive = current.type === "lte";
              break;
            case "eq":
              throw new Error(`equality bound follows range bound on ${field}`);
          }
          expressionIndex++;
        }
        out.push({ kind: "range", ...range });
        break;
      }
    }
    if (expressionIndex < this.bounds.length) {
      const expression = this.bounds[expressionIndex]!;
      throw new Error(`index range field ${expression.field} is not usable by ${this.indexName}`);
    }
    return out.length ? out : undefined;
  }

  // An index-bounded read is tracked by its bounds so a later write invalidates the watcher only
  // when the written row can fall inside them; anything else reads the table wholesale.
  private track(): void {
    if (this.tracker === undefined) return;
    if (this.tracker.scan === undefined || this.indexName === undefined || !this.matchers.length) {
      this.tracker.table(this.def.name);
      return;
    }
    this.tracker.scan(this.def.name, (doc) => this.matchesBounds(doc));
  }

  private matchesBounds(doc: RawDoc): boolean {
    for (const matcher of this.matchers) {
      const expression = matcher.expression;
      const value =
        expression.field === "_id" || expression.field === "_creationTime"
          ? doc[expression.field]
          : readFieldPath(doc, matcher.segments);
      switch (expression.type) {
        case "eq":
          if (!equalsConvex(value, expression.value)) return false;
          break;
        case "gt":
          if (compareConvex(value, expression.value) <= 0) return false;
          break;
        case "gte":
          if (compareConvex(value, expression.value) < 0) return false;
          break;
        case "lt":
          if (compareConvex(value, expression.value) >= 0) return false;
          break;
        case "lte":
          if (compareConvex(value, expression.value) > 0) return false;
          break;
      }
    }
    return true;
  }

  private withPlan(plan: QueryPlan): QueryBuilder<DM, T> {
    return new QueryBuilder(
      this.store,
      this.def,
      this.overlay,
      this.tracker,
      {
        bounds: Object.hasOwn(plan, "bounds") ? plan.bounds : this.bounds,
        indexName: plan.indexName ?? this.indexName,
        initializer: plan.initializer ?? false,
        limit: Object.hasOwn(plan, "limit") ? plan.limit : this.limitCount,
        orderDir: plan.orderDir ?? this.orderDir,
        orderSet: plan.orderSet ?? this.orderSet,
        predicates: plan.predicates ?? this.predicates,
      },
      this.view,
      this.disclosure,
    );
  }

  private consumeForUse(): QueryBuilder<DM, T> {
    if (this.initializer) {
      return this.withPlan({ initializer: false });
    }
    if (this.consumed) {
      throw new Error(
        "A query can only be chained once and can't be chained after iteration begins.",
      );
    }
    this.consumed = true;
    return this;
  }
}

function validateNonNegativeInteger(value: number, method: string): void {
  if (!Number.isSafeInteger(value) || value < 0) {
    throw new Error(`${method}: n must be a non-negative integer`);
  }
}

function validatePositiveInteger(value: number, method: string): void {
  if (!Number.isSafeInteger(value) || value <= 0) {
    throw new Error(`${method}: n must be a positive integer`);
  }
}

function boundsAreExact(bounds: Bound[] | undefined): boolean {
  return !bounds?.some(
    (bound) =>
      (bound.kind === "eq" && bound.value === PENDING_COMMIT_TS) ||
      (bound.kind === "range" &&
        (bound.lower === PENDING_COMMIT_TS ||
          bound.upper === PENDING_COMMIT_TS ||
          (bound.lower === undefined && bound.lowerInclusive !== undefined) ||
          (bound.upper === undefined && bound.upperInclusive !== undefined))),
  );
}

function boundsHavePendingCommitTs(bounds: Bound[] | undefined): boolean {
  return (
    bounds?.some(
      (bound) =>
        (bound.kind === "eq" && bound.value === PENDING_COMMIT_TS) ||
        (bound.kind === "range" &&
          (bound.lower === PENDING_COMMIT_TS || bound.upper === PENDING_COMMIT_TS)),
    ) === true
  );
}

const END = Symbol("end-cursor");
const PAGE_CURSOR_END = toBase64Url(JSON.stringify({ e: true }));

function encodePageCursor(key: KeyTuple, fields: readonly OrderField[]): string {
  const missing: number[] = [];
  const values = key.map((value, i) => {
    if (value === undefined) {
      missing.push(i);
      return null;
    }
    return convexToJson(value as Value);
  });
  return toBase64Url(
    JSON.stringify({ f: fields.map((field) => field.field), k: values, u: missing }),
  );
}

export function pageCursor(value: unknown): string | undefined {
  if (typeof value !== "string") return undefined;
  try {
    decodePageCursor(value);
    return value;
  } catch {
    return undefined;
  }
}

/** A page cursor's index fields, key values, and the positions whose value was absent. */
function cursorParts(cursor: string): {
  fields: string[];
  keys: JSONValue[];
  missing: Set<number>;
} {
  let parsed: JSONValue;
  try {
    parsed = JSON.parse(fromBase64Url(cursor)) as JSONValue;
  } catch {
    throw invalidCursor(cursor);
  }
  if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) {
    throw invalidCursor(cursor);
  }
  const { f: fields, k: keys, u: missing } = parsed;
  if (
    !Array.isArray(fields) ||
    !Array.isArray(keys) ||
    !Array.isArray(missing) ||
    fields.length !== keys.length
  ) {
    throw invalidCursor(cursor);
  }
  return {
    fields: fields.map((field) => {
      if (typeof field !== "string") throw invalidCursor(cursor);
      return field;
    }),
    keys,
    missing: new Set(
      missing.map((index) => {
        if (typeof index !== "number") throw invalidCursor(cursor);
        return index;
      }),
    ),
  };
}
const invalidCursor = (cursor: string): Error => new Error(`invalid pagination cursor: ${cursor}`);

function decodePageCursor(cursor: string | null): KeyTuple | typeof END | undefined {
  if (cursor === null) return undefined;
  if (cursor === PAGE_CURSOR_END) return END;
  const { keys, missing } = cursorParts(cursor);
  return keys.map((value, i) => (missing.has(i) ? undefined : jsonToConvex(value)));
}

export function pageCursorBoundary(cursor: string):
  | {
      rowId: string;
      values: Array<{ field: string; value?: JSONValue; missing?: true }>;
    }
  | undefined {
  if (cursor === PAGE_CURSOR_END) return undefined;
  const { fields, keys, missing } = cursorParts(cursor);
  const rowId = keys.at(-1);
  if (typeof rowId !== "string" || missing.has(keys.length - 1)) {
    throw new Error("pagination cursor has no document boundary");
  }
  return {
    rowId,
    values: fields.map((field, index) =>
      missing.has(index) ? { field, missing: true } : { field, value: keys[index] },
    ),
  };
}

function toBase64Url(text: string): string {
  const bytes = new TextEncoder().encode(text);
  let binary = "";
  for (const byte of bytes) binary += String.fromCharCode(byte);
  return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

function fromBase64Url(encoded: string): string {
  const binary = atob(encoded.replace(/-/g, "+").replace(/_/g, "/"));
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) bytes[i] = binary.charCodeAt(i);
  return new TextDecoder().decode(bytes);
}

function unique<T>(values: T[]): T[] {
  return [...new Set(values)];
}

function readVersion(
  docs: readonly RawDoc[],
  versions: Record<string, number> | undefined,
): number {
  if (versions === undefined) return 0;
  let version = 0;
  for (const doc of docs) {
    const seq = versions[doc._id];
    if (typeof seq === "number" && seq > version) version = seq;
  }
  return version;
}

function docValue(doc: RawDoc, key: OrderField): unknown {
  if (key.field === "_id" || key.field === "_creationTime") return doc[key.field];
  return readFieldPath(doc, key.segments);
}

function createFilterBuilder<
  DM extends GenericDataModel,
  T extends TableNamesInDataModel<DM>,
>(): ConvexFilterBuilder<NamedTableInfo<DM, T>> {
  const builder = {
    eq: (l: unknown, r: unknown) =>
      expr((doc) => compare("eq", evalExpression(l, doc), evalExpression(r, doc))),
    neq: (l: unknown, r: unknown) =>
      expr((doc) => compare("neq", evalExpression(l, doc), evalExpression(r, doc))),
    lt: (l: unknown, r: unknown) =>
      expr((doc) => compare("lt", evalExpression(l, doc), evalExpression(r, doc))),
    lte: (l: unknown, r: unknown) =>
      expr((doc) => compare("lte", evalExpression(l, doc), evalExpression(r, doc))),
    gt: (l: unknown, r: unknown) =>
      expr((doc) => compare("gt", evalExpression(l, doc), evalExpression(r, doc))),
    gte: (l: unknown, r: unknown) =>
      expr((doc) => compare("gte", evalExpression(l, doc), evalExpression(r, doc))),
    add: (l: unknown, r: unknown) =>
      expr((doc) => numeric("add", evalExpression(l, doc), evalExpression(r, doc))),
    sub: (l: unknown, r: unknown) =>
      expr((doc) => numeric("sub", evalExpression(l, doc), evalExpression(r, doc))),
    mul: (l: unknown, r: unknown) =>
      expr((doc) => numeric("mul", evalExpression(l, doc), evalExpression(r, doc))),
    div: (l: unknown, r: unknown) =>
      expr((doc) => numeric("div", evalExpression(l, doc), evalExpression(r, doc))),
    mod: (l: unknown, r: unknown) =>
      expr((doc) => numeric("mod", evalExpression(l, doc), evalExpression(r, doc))),
    neg: (x: unknown) => expr((doc) => negate(evalExpression(x, doc))),
    not: (x: unknown) => expr((doc) => !asBoolean(evalExpression(x, doc))),
    and: (...exprs: unknown[]) =>
      expr((doc) => exprs.every((candidate) => asBoolean(evalExpression(candidate, doc)))),
    or: (...exprs: unknown[]) =>
      expr((doc) => exprs.some((candidate) => asBoolean(evalExpression(candidate, doc)))),
    field: (fieldPath: string) => {
      const segments = compileFieldPath(fieldPath);
      return expr((doc) => readFieldPath(doc, segments));
    },
  };
  return builder as unknown as ConvexFilterBuilder<NamedTableInfo<DM, T>>;
}

// The one place a stored row becomes the table's typed document: rows passed schema validation
// on write, and the schema is what the data model was generated from.
export function typed<DM extends GenericDataModel, T extends TableNamesInDataModel<DM>>(
  docs: readonly RawDoc[],
): Doc<DM, T>[] {
  return docs as unknown as Doc<DM, T>[];
}

export function typedDoc<DM extends GenericDataModel, T extends TableNamesInDataModel<DM>>(
  doc: RawDoc | null,
): Doc<DM, T> | null {
  return typed<DM, T>(doc === null ? [] : [doc])[0] ?? null;
}

// Expressions are recognized by identity: only `expr` makes one, so a filter value that merely
// looks like one is a plain value.
const expressions = new WeakMap<object, RuntimeExpression<unknown>>();
function expr<T>(evalFn: (doc: RawDoc) => T): RuntimeExpression<T> {
  const expression: RuntimeExpression<T> = { kind: "expression", eval: evalFn };
  expressions.set(expression, expression);
  return expression;
}

function expression(value: unknown): RuntimeExpression<unknown> | undefined {
  return typeof value === "object" && value !== null ? expressions.get(value) : undefined;
}

function evalExpression(value: unknown, doc: RawDoc): unknown {
  const found = expression(value);
  return found === undefined ? value : found.eval(doc);
}

function compare(op: "eq" | "neq" | "lt" | "lte" | "gt" | "gte", l: unknown, r: unknown): boolean {
  const c = compareConvex(l, r);
  switch (op) {
    case "eq":
      return c === 0;
    case "neq":
      return c !== 0;
    case "lt":
      return c < 0;
    case "lte":
      return c <= 0;
    case "gt":
      return c > 0;
    case "gte":
      return c >= 0;
  }
}

function numeric(op: "add" | "sub" | "mul" | "div" | "mod", l: unknown, r: unknown): unknown {
  if (typeof l === "bigint" && typeof r === "bigint") {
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
  if (typeof l !== "number" || typeof r !== "number")
    throw new Error(`filter ${op}: values must have the same numeric type`);
  const ln = l;
  const rn = r;
  switch (op) {
    case "add":
      return ln + rn;
    case "sub":
      return ln - rn;
    case "mul":
      return ln * rn;
    case "div":
      return ln / rn;
    case "mod":
      return ln % rn;
  }
}

function negate(value: unknown): unknown {
  if (typeof value === "number") return -value;
  if (typeof value === "bigint") return -value;
  throw new Error("filter neg: value must be numeric");
}

function asBoolean(value: unknown): boolean {
  if (typeof value !== "boolean") throw new Error("filter expression must evaluate to a boolean");
  return value;
}

function toColValue(value: unknown): ColValue {
  if (value === commitTsPlaceholder) return PENDING_COMMIT_TS;
  if (value === undefined) return undefined;
  if (value === null) return null;
  if (
    typeof value === "string" ||
    typeof value === "bigint" ||
    typeof value === "boolean" ||
    typeof value === "number"
  ) {
    return value;
  }
  throw new Error(`query bound value is not supported: ${describeValue(value)}`);
}

function describeValue(value: unknown): string {
  if (typeof value === "number") return Number.isNaN(value) ? "NaN" : String(value);
  if (typeof value === "undefined") return "undefined";
  return JSON.stringify(value) ?? typeof value;
}
