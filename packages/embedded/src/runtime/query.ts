import type {
  DocumentByName as Doc,
  FilterBuilder as ConvexFilterBuilder,
  GenericDataModel,
  IndexNames,
  IndexRange as ConvexIndexRange,
  IndexRangeBuilder as ConvexIndexRangeBuilder,
  NamedIndex,
  NamedTableInfo,
  PaginationOptions,
  PaginationResult,
  Query as ConvexQuery,
  TableNamesInDataModel,
} from "convex/server";
import { convexToJson, jsonToConvex } from "convex/values";
import type { JSONValue } from "convex/values";
import {
  DEFAULT_READ_PAGE,
  type Bound,
  type ColValue,
  type DocPage,
  type IndexDef,
  PENDING_COMMIT_TS,
  type RuntimeStorageReader,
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
} from "../schema/disclosure";
import type { ReadAuthority } from "./cache";
import { Value } from "./value";
import { column } from "./doc";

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
  scan?(table: string, match: (doc: StoredDoc) => boolean): void;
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
  staged: readonly StoredDoc[];
  deleted: ReadonlySet<string>;
}

type FilterPredicate<DM extends GenericDataModel, T extends TableNamesInDataModel<DM>> = Parameters<
  ConvexQuery<NamedTableInfo<DM, T>>["filter"]
>[0];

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

type RangeType = "eq" | "gt" | "gte" | "lt" | "lte";

interface RangeExpression {
  type: RangeType;
  field: string;
  value: ColValue;
}

/** The receiver of a `withIndex` range callback: each bound narrows the next index field. */
class Range {
  private consumed = false;

  constructor(private readonly expressions: readonly RangeExpression[] = []) {}

  eq(field: string, value: ColValue): Range {
    return this.next("eq", field, value);
  }

  gt(field: string, value: ColValue): Range {
    return this.next("gt", field, value);
  }

  gte(field: string, value: ColValue): Range {
    return this.next("gte", field, value);
  }

  lt(field: string, value: ColValue): Range {
    return this.next("lt", field, value);
  }

  lte(field: string, value: ColValue): Range {
    return this.next("lte", field, value);
  }

  /** The store's bounds for `index`: equalities on its leading fields, then at most one range. */
  bounds(index: IndexDef): Bound[] | undefined {
    this.consume();
    const out: Bound[] = [];
    let at = 0;
    for (const field of index.fields) {
      const expression = this.expressions[at];
      if (!expression) break;
      if (expression.field !== field) {
        throw new Error(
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
              throw new Error(`duplicate lower bound on ${field}`);
            range.lower = current.value;
            range.lowerInclusive = current.type === "gte";
            break;
          case "lt":
          case "lte":
            if (range.upperInclusive !== undefined)
              throw new Error(`duplicate upper bound on ${field}`);
            range.upper = current.value;
            range.upperInclusive = current.type === "lte";
            break;
          case "eq":
            throw new Error(`equality bound follows range bound on ${field}`);
        }
      }
      out.push(range);
      break;
    }
    const unused = this.expressions[at];
    if (unused !== undefined) {
      throw new Error(`index range field ${unused.field} is not usable by ${index.name}`);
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
      throw new Error(
        "IndexRangeBuilder has already been used! Chain your method calls like `q => q.eq(...).eq(...)`. See https://docs.convex.dev/using/indexes",
      );
    }
    this.consumed = true;
  }
}

interface QueryPlan {
  bounds?: Bound[];
  indexName?: string;
  initializer?: boolean;
  limit?: number;
  orderSet?: boolean;
  orderDir?: "asc" | "desc";
  predicates?: readonly ((doc: StoredDoc) => boolean)[];
}

type KeyTuple = readonly unknown[];

const FIRST_PAGE = 64;
const MAX_COMMIT_TS = (1n << 63n) - 1n;
const MIN_PAGE = 16;

export class Query<
  DM extends GenericDataModel,
  T extends TableNamesInDataModel<DM>,
> implements OrderedQuery<DM, T> {
  private readonly bounds: Bound[] | undefined;
  private consumed = false;
  private readonly indexName: string | undefined;
  private readonly indexFields: string[];
  private readonly initializer: boolean;
  private readonly limitCount: number | undefined;
  private readonly orderDir: "asc" | "desc";
  private readonly orderSet: boolean;
  private readonly predicates: readonly ((doc: StoredDoc) => boolean)[];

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
    this.indexFields = def.indexes.find((i) => i.name === plan.indexName)?.fields ?? [];
    this.initializer = plan.initializer ?? true;
    this.limitCount = plan.limit;
    this.orderDir = plan.orderDir ?? "asc";
    this.orderSet = plan.orderSet ?? false;
    this.predicates = plan.predicates ?? [];
  }

  fullTableScan(): Query<DM, T> {
    if (!this.initializer) {
      throw new Error("fullTableScan can only be called on a table query initializer.");
    }
    return this.withPlan({ bounds: undefined, indexName: undefined });
  }

  withIndex<I extends IndexNames<NamedTableInfo<DM, T>>>(
    index: I,
    range?: (
      q: ConvexIndexRangeBuilder<Doc<DM, T>, NamedIndex<NamedTableInfo<DM, T>, I>>,
    ) => ConvexIndexRange,
  ): Query<DM, T> {
    if (!this.initializer) {
      throw new Error("withIndex can only be called on a table query initializer.");
    }
    const declared = this.def.indexes.find((i) => i.name === index);
    if (!declared) throw new Error(`unknown index ${String(index)} on table ${this.def.name}`);
    let bounds: Bound[] | undefined;
    if (range) {
      // The callback is typed by Convex's own index-range builder; `Range` answers the same calls.
      const builder = range(
        new Range() as unknown as ConvexIndexRangeBuilder<
          Doc<DM, T>,
          NamedIndex<NamedTableInfo<DM, T>, I>
        >,
      );
      if (!(builder instanceof Range)) {
        throw new Error("Index range callback must return a range builder.");
      }
      bounds = builder.bounds(declared);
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
    // The callback is typed by Convex's own filter builder; `Filter` answers the same calls.
    const expression = predicate(
      new Filter() as unknown as ConvexFilterBuilder<NamedTableInfo<DM, T>>,
    );
    return query.withPlan({
      predicates: [...query.predicates, (doc) => truth(Expression.read(expression, doc))],
    });
  }

  take(n: number): Promise<Doc<DM, T>[]> {
    integer(n, "take", 0);
    if (n === 0) return Promise.resolve([]);
    return this.consumeForUse().withPlan({ limit: n }).collect();
  }

  async collect(): Promise<Doc<DM, T>[]> {
    const query = this.consumeForUse();
    const docs: StoredDoc[] = [];
    for await (const batch of query.batches()) docs.push(...batch);
    // A plain index read is served from the store's frozen rows and shared as it is; staged rows
    // and a filtered result stay the handler's to change, and a guard hiding keys cannot freeze.
    if (query.activeOverlay() === undefined && !query.predicates.length && !query.hidden()) {
      Value.freeze(docs);
    }
    return typed<DM, T>(docs);
  }

  async count(): Promise<number> {
    const query = this.consumeForUse();
    query.tracker?.table(query.def.name);
    query.tracker?.authority?.readCount();
    const overlay = query.activeOverlay();
    if (
      query.store.capabilities?.hasExactBounds === true &&
      !query.predicates.length &&
      boundsExact(query.bounds)
    ) {
      if (overlay) return query.countWithOverlay(overlay);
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
    const [first] = await this.consumeForUse().withPlan({ limit: 1 }).collect();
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
    integer(n, "limit", 0);
    const query = this.consumeForUse();
    return query.withPlan({
      limit: query.limitCount === undefined ? n : Math.min(query.limitCount, n),
    });
  }

  async paginate(options: PaginationOptions): Promise<PaginationResult<Doc<DM, T>>> {
    integer(options.numItems, "paginate", 1);
    const query = this.consumeForUse();
    const orderFields = query.orderFields();
    const signature = query.signature();
    const start = PageCursor.read(options.cursor, signature);
    const end = PageCursor.read(options.endCursor ?? null, signature);
    if (start?.end) {
      return {
        continueCursor: PageCursor.END,
        isDone: true,
        page: [],
        pageStatus: null,
        splitCursor: null,
      };
    }
    const after = start?.key;
    const endKey = end?.end === false ? end.key : undefined;
    const page: StoredDoc[] = [];
    let lastKey: KeyTuple | undefined;
    let exhausted = true;
    outer: for await (const batch of query.batches(after, options.numItems)) {
      for (const doc of batch) {
        const key = query.key(doc, orderFields);
        if (endKey !== undefined && query.compareKeys(key, endKey) > 0) {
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
    const continueCursor =
      end !== undefined
        ? (options.endCursor ?? PageCursor.END)
        : exhausted || lastKey === undefined
          ? PageCursor.END
          : PageCursor.encode(lastKey, orderFields, signature);
    return {
      continueCursor,
      isDone: end === undefined ? exhausted : end.end && exhausted,
      page: typed<DM, T>(page),
      pageStatus: null,
      splitCursor: null,
    };
  }

  async *[Symbol.asyncIterator](): AsyncIterator<Doc<DM, T>> {
    for await (const batch of this.consumeForUse().batches()) {
      for (const doc of batch) yield typed<DM, T>(doc);
    }
  }

  // Every stored row passed schema validation on write, so a raw row is the table's document.
  private async *batches(
    after?: KeyTuple,
    limitHint?: number,
  ): AsyncGenerator<readonly StoredDoc[], void, undefined> {
    this.track();
    if (this.limitCount === 0) return;
    const orderFields = this.orderFields();
    const byOrder = (a: StoredDoc, b: StoredDoc): number =>
      this.compareKeys(this.key(a, orderFields), this.key(b, orderFields));
    const overlay = this.activeOverlay();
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
    const passes = (doc: StoredDoc): boolean =>
      this.matchesBounds(doc) &&
      doc._id !== afterId &&
      (after === undefined || this.compareKeys(this.key(doc, orderFields), after) > 0) &&
      this.predicates.every((predicate) => predicate(doc));

    for await (const page of this.pages(firstPage, after)) {
      const out: StoredDoc[] = [];
      for (const doc of page) {
        for (
          let next = staged[stagedIndex];
          next !== undefined && byOrder(next, doc) < 0;
          next = staged[++stagedIndex]
        ) {
          if (passes(next)) {
            out.push(next);
            if (limit !== undefined && ++emitted >= limit) {
              yield out;
              return;
            }
          }
        }
        if (overlay?.deleted.has(doc._id) || overridden?.has(doc._id)) continue;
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

    const out: StoredDoc[] = [];
    for (let next = staged[stagedIndex]; next !== undefined; next = staged[++stagedIndex]) {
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
  ): AsyncGenerator<readonly StoredDoc[], void, undefined> {
    const { bounds } = this;
    const resumeAfterKey = after?.map((value) => column(value, "index key"));
    const pendingBound = boundsPending(bounds);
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
      await this.recordPage(
        page,
        pendingBound ? page.docs.filter((doc) => this.matchesBounds(doc)) : page.docs,
      );
      const docs = this.deviceDocs(page.docs, page.deviceFields);
      if (docs.length) yield docs;
      if (page.cursor === null) return;
      cursor = page.cursor;
      pageSize = Math.min(pageSize * 2, DEFAULT_READ_PAGE);
    }
  }

  private disclosedMergeFields(): string[] | undefined {
    if (this.disclosure === undefined) return undefined;
    return disclosedFields(this.disclosure, this.def.name, this.mergeFields());
  }

  private mergeFields(): string[] {
    return (this.def.mergeFields ?? []).map(({ field }) => field);
  }

  /** Whether the function's disclosure withholds a merge field of this table. */
  private hidden(): boolean {
    const all = this.mergeFields();
    return hidesMergeFields(all, disclosedFields(this.disclosure, this.def.name, all));
  }

  private deviceDocs(
    docs: StoredDoc[],
    fields: Record<string, Record<string, unknown>> | undefined,
  ): StoredDoc[] {
    const all = this.mergeFields();
    const selected = disclosedFields(this.disclosure, this.def.name, all);
    const hidden = this.hidden();
    const overlay =
      this.view === "device" && this.def.placement === "replicated" ? fields : undefined;
    if (overlay === undefined && !hidden) return docs;
    const projected = docs.map((doc) => {
      const local =
        overlay === undefined ? undefined : omitHiddenFields(overlay[doc._id], all, selected);
      // A guard that filters keys cannot wrap a frozen stored row, so it wraps a copy instead.
      const withFields: StoredDoc = local === undefined && !hidden ? doc : { ...doc, ...local };
      return guardDisclosure(this.def.name, withFields, all, selected);
    });
    if (!hidden) Value.freeze(projected);
    return projected;
  }

  private activeOverlay(): QueryOverlay | undefined {
    const overlay = this.overlay?.();
    return overlay && (overlay.staged.length || overlay.deleted.size) ? overlay : undefined;
  }

  private async countWithOverlay(overlay: QueryOverlay): Promise<number> {
    const overridden = new Set(overlay.staged.map((d) => d._id));
    let n = overlay.staged.filter(
      (d) => !overlay.deleted.has(d._id) && this.matchesBounds(d),
    ).length;
    let cursor: string | undefined;
    do {
      const page = await this.store.key.page.read({
        table: this.def.name,
        index: this.indexName,
        bounds: this.bounds,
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

  private orderFields(): string[] {
    return [...new Set([...this.indexFields, "_creationTime", "_id"])];
  }

  /** What a cursor of this read stands for: the range it walks, so another read cannot use it. */
  private signature(): string {
    const column = (value: ColValue | undefined): JSONValue => {
      if (value === undefined) return [];
      if (typeof value === "object" && value !== null) return ["commitTs"];
      return [convexToJson(value)];
    };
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

  private key(doc: StoredDoc, orderFields: readonly string[]): KeyTuple {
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

  private async recordPage(page: DocPage, witnessed: readonly StoredDoc[]): Promise<void> {
    for (const doc of page.docs) this.tracker?.doc?.(this.def.name, doc._id);
    this.tracker?.authority?.readRange(this.indexName !== undefined);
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
    this.tracker.scan(this.def.name, (doc) => this.matchesBounds(doc));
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

  private withPlan(plan: QueryPlan): Query<DM, T> {
    return new Query(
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

  private consumeForUse(): Query<DM, T> {
    if (this.initializer) return this.withPlan({ initializer: false });
    if (this.consumed) {
      throw new Error(
        "A query can only be chained once and can't be chained after iteration begins.",
      );
    }
    this.consumed = true;
    return this;
  }
}

function integer(value: number, method: string, min: number): void {
  if (!Number.isSafeInteger(value) || value < min) {
    throw new Error(`${method}: n must be a ${min === 0 ? "non-negative" : "positive"} integer`);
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
      return convexToJson(Value.check(value));
    });
    return base64url(JSON.stringify({ f: fields, k: values, u: missing, q: query }));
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
    if (cursor === undefined) throw new Error(`invalid pagination cursor: ${text}`);
    if (!cursor.end && cursor.query !== query) {
      throw new Error(
        "Tried to run a query starting from a cursor, but it looks like this cursor is from a different query.",
      );
    }
    return cursor;
  }

  get end(): boolean {
    return this.text === PageCursor.END;
  }

  get key(): KeyTuple {
    return this.keys.map((value, i) => (this.missing.has(i) ? undefined : jsonToConvex(value)));
  }

  /** The row the cursor stands after, or `undefined` at the end of the range. */
  get boundary(): CursorBoundary | undefined {
    if (this.end) return undefined;
    const rowId = this.keys.at(-1);
    if (typeof rowId !== "string" || this.missing.has(this.keys.length - 1)) {
      throw new Error("pagination cursor has no document boundary");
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
export function typed(docs: StoredDoc | StoredDoc[]): unknown {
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
  eq(l: unknown, r: unknown): Expression<boolean> {
    return this.compare("eq", l, r);
  }

  neq(l: unknown, r: unknown): Expression<boolean> {
    return this.compare("neq", l, r);
  }

  lt(l: unknown, r: unknown): Expression<boolean> {
    return this.compare("lt", l, r);
  }

  lte(l: unknown, r: unknown): Expression<boolean> {
    return this.compare("lte", l, r);
  }

  gt(l: unknown, r: unknown): Expression<boolean> {
    return this.compare("gt", l, r);
  }

  gte(l: unknown, r: unknown): Expression<boolean> {
    return this.compare("gte", l, r);
  }

  add(l: unknown, r: unknown): Expression<unknown> {
    return this.arithmetic("add", l, r);
  }

  sub(l: unknown, r: unknown): Expression<unknown> {
    return this.arithmetic("sub", l, r);
  }

  mul(l: unknown, r: unknown): Expression<unknown> {
    return this.arithmetic("mul", l, r);
  }

  div(l: unknown, r: unknown): Expression<unknown> {
    return this.arithmetic("div", l, r);
  }

  mod(l: unknown, r: unknown): Expression<unknown> {
    return this.arithmetic("mod", l, r);
  }

  neg(x: unknown): Expression<unknown> {
    return new Expression((doc) => {
      const value = Expression.read(x, doc);
      if (typeof value === "number" || typeof value === "bigint") return -value;
      throw new Error("filter neg: value must be numeric");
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
      compared(op, Value.compare(Expression.read(l, doc), Expression.read(r, doc))),
    );
  }

  private arithmetic(op: Arithmetic, l: unknown, r: unknown): Expression<unknown> {
    return new Expression((doc) => numeric(op, Expression.read(l, doc), Expression.read(r, doc)));
  }
}

function compared(op: Comparison, c: number): boolean {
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

function numeric(op: Arithmetic, l: unknown, r: unknown): unknown {
  if (typeof l === "bigint" && typeof r === "bigint") return arithmetic(op, l, r);
  if (typeof l === "number" && typeof r === "number") return arithmetic(op, l, r);
  throw new Error(`filter ${op}: values must have the same numeric type`);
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
  if (typeof value !== "boolean") throw new Error("filter expression must evaluate to a boolean");
  return value;
}
