import type {
  GenericDocument,
  GenericTableInfo,
  IndexRange,
  IndexRangeBuilder,
  OrderedQuery,
  PaginationOptions,
  PaginationResult,
  Query,
  QueryInitializer,
} from "convex/server";
import { hostedError } from "../lib/error";

import { jsonToConvex, type JSONValue } from "convex/values";

import { canonicalJson } from "../lib/hash";
import { assertReplicatedIndex } from "../schema/define";
import { fieldValue } from "../schema/field";
import type { Capture } from "./capture";
import { IndexKey } from "./key";
import type { Boundary, Measured } from "./query";
import { Range } from "./range";

export type HostedQuery = QueryInitializer<GenericTableInfo>;

const TO_REFERENCE_PATH: unique symbol = Symbol.for("toReferencePath");
const COMPONENT_PREFIX = "_reference/childComponent/embedded/";

/**
 * The path a Convex function reference addresses, or `undefined` for anything else. Convex builds
 * references as proxies with only a `get` trap, so the symbol is read, never tested with `in`.
 */
export function referencePath(reference: unknown): string | undefined {
  if (typeof reference !== "object" || reference === null) return undefined;
  const path: unknown = Reflect.get(reference, TO_REFERENCE_PATH);
  return typeof path === "string" ? path : undefined;
}

/** The path of a reference into the embedded component, or `undefined` for any other target. */
export function componentPath(reference: unknown): string | undefined {
  const path = referencePath(reference);
  return path?.startsWith(COMPONENT_PREFIX) ? path : undefined;
}

/** Where a hosted query reads: its index, the range recorded on it, its order, and any filter. */
interface Source {
  index: string;
  range: Range;
  order: "asc" | "desc";
  filtered: boolean;
}

type RangeBuilder = IndexRangeBuilder<GenericDocument, string[]>;
type RangeCallback = (q: RangeBuilder) => IndexRange;
/** An index range builder over any index's fields, as the read's own range names them. */
interface Bounds extends IndexRange {
  eq(field: string, value: unknown): Bounds;
  gt(field: string, value: unknown): Bounds;
  gte(field: string, value: unknown): Bounds;
  lt(field: string, value: unknown): Bounds;
  lte(field: string, value: unknown): Bounds;
}
/** Builds the query afresh over its index with `range` in place of the one it was given. */
type Rebuild = (range: RangeCallback) => HostedQuery;

/** Where a page run starts past a device's boundary: the query it reads and the rows it skips. */
interface Started {
  query: HostedQuery;
  skip: number;
  near: Uint8Array | undefined;
}

/**
 * The hosted query with every row it yields projected through the capture, and the range it
 * read recorded as a topic of the query's reads.
 */
export class ProjectedQuery implements HostedQuery {
  constructor(
    private readonly capture: Capture,
    private readonly table: string,
    private inner: HostedQuery,
    /** Builds `inner` afresh: a Convex query reads once, and a seek reads the range again. */
    private make: () => HostedQuery,
    private readonly source: Source = {
      index: "by_creation_time",
      range: Range.record(undefined),
      order: "asc",
      filtered: false,
    },
    /** `null` for a search, whose order no index range bounds. */
    private rebuild: Rebuild | null = (range) =>
      make().withIndex("by_creation_time", range) as HostedQuery,
  ) {}

  fullTableScan(): Query<GenericTableInfo> {
    return this.next((query) => query.fullTableScan(), {}, this.rebuild);
  }

  withIndex(...args: Parameters<HostedQuery["withIndex"]>): Query<GenericTableInfo> {
    assertReplicatedIndex(this.capture.placements, this.table, args[0]);
    const range = this.capture.reads === undefined ? this.source.range : Range.record(args[1]);
    const make = this.make;
    return this.next(
      (query) => query.withIndex(...args),
      { index: args[0], range },
      (bound) => make().withIndex(args[0], bound) as HostedQuery,
    );
  }

  withSearchIndex(
    ...args: Parameters<HostedQuery["withSearchIndex"]>
  ): OrderedQuery<GenericTableInfo> {
    assertReplicatedIndex(this.capture.placements, this.table, args[0]);
    return this.next((query) => query.withSearchIndex(...args), {}, null);
  }

  order(order: "asc" | "desc"): OrderedQuery<GenericTableInfo> {
    return this.next((query) => query.order(order), { order });
  }

  filter(predicate: Parameters<HostedQuery["filter"]>[0]): this {
    this.inner = this.inner.filter(predicate);
    const make = this.make;
    // Hosted queries narrow through one object; `filter` keeps the query's own type.
    this.make = () => make().filter(predicate) as HostedQuery;
    const rebuild = this.rebuild;
    this.rebuild =
      rebuild === null ? null : (range) => rebuild(range).filter(predicate) as HostedQuery;
    this.source.filtered = true;
    return this;
  }

  async paginate(options: PaginationOptions): Promise<PaginationResult<GenericDocument>> {
    const boundary = this.capture.seek;
    this.capture.seek = undefined;
    const { query, skip, near } =
      boundary === undefined
        ? { query: this.inner, skip: 0, near: undefined }
        : await this.start(boundary, options.cursor === null);
    if (near !== undefined) this.capture.start = { cursor: null, near: near.slice().buffer };
    const asked = skip === 0 ? options : { ...options, numItems: options.numItems + skip };
    const { index, range, order, filtered } = this.source;
    const read = await this.capture.paginated(
      canonicalJson({ table: this.table, index, order, filtered, asked }),
      () => query.paginate(asked),
    );
    const page = skip === 0 ? read : { ...read, page: read.page.slice(skip) };
    const measure = this.capture.measure;
    if (measure !== undefined) {
      this.capture.measure = undefined;
      this.capture.measured = await this.measured(page, measure);
    }
    this.capture.reads?.range(this.table, index, range, {
      order,
      rows: page.page,
      isDone: page.isDone,
      filtered,
    });
    return { ...page, page: await this.capture.projectRows(this.table, page.page) };
  }

  async collect(): Promise<GenericDocument[]> {
    this.read();
    return this.capture.projectRows(this.table, await this.inner.collect());
  }

  async take(n: number): Promise<GenericDocument[]> {
    this.read();
    return this.capture.projectRows(this.table, await this.inner.take(n));
  }

  async first(): Promise<GenericDocument | null> {
    this.read();
    return this.capture.project(this.table, await this.inner.first());
  }

  /**
   * Convex's `unique`, whose error it repeats. The rows of a `unique` that throws are recorded:
   * they were read but never returned, and a delete of one carries no index keys to the fan, so
   * only their row topics let it reach the page.
   */
  async unique(): Promise<GenericDocument | null> {
    this.read();
    const rows = await this.inner.take(2);
    const [first, second] = rows;
    if (first !== undefined && second !== undefined) {
      for (const row of rows) this.capture.reads?.row(this.table, String(row._id));
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `unique() query returned more than one result from table ${this.table}:
 [${String(first._id)}, ${String(second._id)}, ...]`,
      );
    }
    return this.capture.project(this.table, first ?? null);
  }

  async *[Symbol.asyncIterator](): AsyncIterator<GenericDocument> {
    this.read();
    for await (const row of this.inner) {
      const projected = await this.capture.project(this.table, row);
      if (projected !== null) yield projected;
    }
  }

  private read(): void {
    this.capture.reads?.range(this.table, this.source.index, this.source.range);
  }

  /**
   * The query a page run past `boundary` reads, and the rows its first run skips: every run of a
   * page that starts at a device's boundary reads this one query, its index range narrowed to the
   * boundary's value on the first field past the equality prefix, so the cursors its runs mint
   * name positions in one query (Convex refuses a cursor another query minted). Its first run
   * skips the rows before the boundary that share that value, counted on that value alone, and
   * never reads the rows before them. A search has no index range to narrow: Convex caps the rows
   * it ranks, and its first run skips those before the boundary.
   *
   * A boundary row that still holds the values the cursor read stands at its exact key. One the
   * deployment no longer has there (deleted, or moved by a write) stands before every row holding
   * the values it named, since the key's creation time is the device's: its page may repeat a
   * row the page before it returned, and never skips one.
   */
  private async start(boundary: Boundary, first: boolean): Promise<Started> {
    const { fields, near, value } = await this.position(boundary);
    const rebuild = this.rebuild;
    if (rebuild === null) {
      if (!first) return { query: this.inner, skip: 0, near: undefined };
      return { query: this.inner, skip: await this.before(this.make(), fields, near), near };
    }
    const [field] = fields;
    const range = field === undefined || field === "_id" ? undefined : this.narrowed(field, value);
    if (range === undefined) return { query: this.inner, skip: 0, near: first ? near : undefined };
    const query = rebuild(range.bounded);
    if (!first) return { query, skip: 0, near: undefined };
    const skip =
      range.ties === undefined ? 0 : await this.before(rebuild(range.ties), fields, near);
    return { query, skip, near };
  }

  /** The rows `query` yields before the one past `near`. */
  private async before(
    query: HostedQuery,
    fields: readonly string[],
    near: Uint8Array,
  ): Promise<number> {
    let rows = 0;
    for await (const row of query) {
      if (this.past(row, fields, near)) break;
      rows += 1;
    }
    return rows;
  }

  /**
   * The read's index range narrowed to `value` on `field` from the side its order starts, and the
   * range of the rows equal to it there; `undefined` when `value` is unknown or lies before the
   * range, which then starts where it did.
   */
  private narrowed(
    field: string,
    value: { known: boolean; value: unknown },
  ): { bounded: RangeCallback; ties: RangeCallback | undefined } | undefined {
    if (!value.known) return undefined;
    const fields = this.capture.reads?.fields(
      this.table,
      this.source.index,
      Range.record(undefined),
    );
    if (fields === undefined) return undefined;
    const { equal, lower, upper } = this.source.range;
    const names = fields.slice(0, equal.length);
    const compare = (left: unknown, right: unknown) =>
      IndexKey.compare(IndexKey.encode([left]), IndexKey.encode([right]));
    const asc = this.source.order === "asc";
    const near = asc ? lower : upper;
    const far = asc ? upper : lower;
    // Before the range: the range starts where it did.
    if (
      near !== undefined &&
      (asc ? compare(value.value, near.value) < 0 : compare(value.value, near.value) > 0)
    )
      return undefined;
    const at = { value: value.value, inclusive: true };
    // Past the range: nothing is past the boundary.
    const beyond =
      far !== undefined &&
      (asc ? compare(value.value, far.value) > 0 : compare(value.value, far.value) < 0);
    const start = beyond ? { value: far.value, inclusive: false } : at;
    const prefix = (q: RangeBuilder) => {
      // Convex types a builder by the index it was declared with; this one builds over any index.
      let built = q as unknown as Bounds;
      for (const [index, name] of names.entries()) built = built.eq(name, equal[index]);
      return built;
    };
    const lowered = asc ? start : lower;
    const uppered = asc ? upper : start;
    const bounded: RangeCallback = (q) => {
      const built = prefix(q);
      if (beyond) {
        // An empty range: from the far bound, up to it exclusive.
        const edge = (far ?? at).value;
        return built.gte(field, edge).lt(field, edge);
      }
      const from =
        lowered === undefined
          ? built
          : lowered.inclusive
            ? built.gte(field, lowered.value)
            : built.gt(field, lowered.value);
      if (uppered === undefined) return from;
      return uppered.inclusive ? from.lte(field, uppered.value) : from.lt(field, uppered.value);
    };
    const ties: RangeCallback | undefined = beyond
      ? undefined
      : (q) => prefix(q).eq(field, at.value);
    return { bounded, ties };
  }

  /**
   * The rows of `page` up to `boundary`, and whether the page reads past it: the rows a page
   * pinned past the boundary holds, when this read starts where the page does.
   */
  private async measured(
    page: PaginationResult<GenericDocument>,
    boundary: Boundary,
  ): Promise<Measured> {
    const { fields, near } = await this.position(boundary);
    const rows = page.page.findIndex((row) => this.past(row, fields, near));
    return rows === -1 ? { rows: page.page.length, reached: page.isDone } : { rows, reached: true };
  }

  /**
   * The index fields this read walks, and the key a boundary stands at in its order: a row sorts
   * after the boundary when `past` holds for it.
   */
  private async position(boundary: Boundary): Promise<{
    fields: string[];
    near: Uint8Array;
    value: { known: boolean; value: unknown };
  }> {
    const fields = this.capture.reads?.fields(this.table, this.source.index, this.source.range);
    if (fields === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "An embedded boundary positions only a page's read.");
    const { key, exact, value } = await this.bound(fields, boundary);
    const near =
      this.source.order === "asc" ? key : exact ? IndexKey.below(key) : IndexKey.above(key);
    return { fields: [...fields], near, value };
  }

  private past(row: GenericDocument, fields: readonly string[], near: Uint8Array): boolean {
    const order = IndexKey.compare(
      IndexKey.encode(fields.map((field) => fieldValue(row, field))),
      near,
    );
    return this.source.order === "asc" ? order > 0 : order <= 0;
  }

  /** The key `boundary` names past the range's equality prefix, and whether it is a row's own. */
  private async bound(
    fields: readonly string[],
    boundary: Boundary,
  ): Promise<{ key: Uint8Array; exact: boolean; value: { known: boolean; value: unknown } }> {
    const named = new Map<string, unknown>(
      boundary.values.map((entry) => [
        entry.field,
        "value" in entry ? jsonToConvex(entry.value as JSONValue) : undefined,
      ]),
    );
    const id = this.capture.normalizeId(this.table, boundary.rowId);
    const row = id === null ? null : await this.capture.row(this.table, id);
    if (
      row !== null &&
      boundary.values.every(
        ({ field }) => canonicalJson(fieldValue(row, field)) === canonicalJson(named.get(field)),
      )
    ) {
      const [first] = fields;
      return {
        key: IndexKey.encode(fields.map((field) => fieldValue(row, field))),
        exact: true,
        value: {
          known: first !== undefined,
          value: first === undefined ? undefined : fieldValue(row, first),
        },
      };
    }
    const known = fields.findIndex((field) => !named.has(field));
    const prefix = known === -1 ? fields : fields.slice(0, known);
    const [first] = fields;
    return {
      key: IndexKey.encode(prefix.map((field) => named.get(field))),
      exact: false,
      value: {
        known: first !== undefined && named.has(first),
        value: first === undefined ? undefined : named.get(first),
      },
    };
  }

  // Hosted queries narrow through one object; the projected one keeps its projection.
  private next(
    step: (query: HostedQuery) => Query<GenericTableInfo> | OrderedQuery<GenericTableInfo>,
    source: Partial<Source> = {},
    rebuild?: Rebuild | null,
  ): ProjectedQuery {
    const make = this.make;
    const before = this.rebuild;
    return new ProjectedQuery(
      this.capture,
      this.table,
      step(this.inner) as HostedQuery,
      () => step(make()) as HostedQuery,
      { ...this.source, ...source },
      rebuild !== undefined
        ? rebuild
        : before === null
          ? null
          : (range) => step(before(range)) as HostedQuery,
    );
  }
}
