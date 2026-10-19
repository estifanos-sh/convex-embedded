import type {
  GenericDocument,
  GenericTableInfo,
  OrderedQuery,
  PaginationOptions,
  PaginationResult,
  Query,
  QueryInitializer,
} from "convex/server";
import { errorMessage, hostedError } from "../lib/error";
import { Expression } from "./expression";

import { jsonToConvex, type JSONValue } from "convex/values";

import { canonicalJson } from "../lib/hash";
import { Filter } from "../runtime/filter";
import { Value } from "../runtime/value";
import { Scan } from "../runtime/scan";
import { assertReplicatedIndex } from "../schema/define";
import { fieldValue } from "../schema/field";
import type { Capture } from "./capture";
import { IndexKey } from "./key";
import type { Boundary, Measured } from "./query";
import { Position } from "./position";
import { Range } from "./range";
import { Seek, type RangeCallback } from "./seek";

export type HostedQuery = QueryInitializer<GenericTableInfo>;

const TO_REFERENCE_PATH: unique symbol = Symbol.for("toReferencePath");
const FUNCTION_NAME: unique symbol = Symbol.for("functionName");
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

/**
 * The application function a reference names, as the device's `address` reads it
 * (`device/context/scheduler.ts`): a name or a reference carrying one, never a function handle
 * or a component's reference.
 */
export function applicationName(reference: unknown): string | undefined {
  if (typeof reference === "string")
    return reference.startsWith("function://") ? undefined : reference;
  if ((typeof reference !== "object" && typeof reference !== "function") || reference === null)
    return undefined;
  const name: unknown = Reflect.get(reference, FUNCTION_NAME);
  return typeof name === "string" ? name : undefined;
}

/** The path of a reference into the embedded component, or `undefined` for any other target. */
export function componentPath(reference: unknown): string | undefined {
  const path = referencePath(reference);
  return path?.startsWith(COMPONENT_PREFIX) ? path : undefined;
}

/** Where a hosted query reads: its index, the range recorded on it, its order, and its filters. */
interface Source {
  index: string;
  range: Range;
  order: "asc" | "desc";
  /**
   * Each `filter` as a row test over the expression convex-js serializes: a seek reads its rows
   * unfiltered, to count them as Convex does.
   */
  predicates: readonly ((row: GenericDocument) => boolean)[];
}

/** Builds the query afresh over its index with `range` in place of the one it was given, unfiltered. */
type Rebuild = (range: RangeCallback) => HostedQuery;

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
      predicates: [],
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
    const expression = Expression.decode(Filter.serialize(predicate));
    const test = (row: GenericDocument): boolean => {
      try {
        return expression.passes(row);
      } catch (error) {
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", errorMessage(error));
      }
    };
    this.source.predicates = [...this.source.predicates, test];
    return this;
  }

  async paginate(options: PaginationOptions): Promise<PaginationResult<GenericDocument>> {
    const refusal = Scan.refusal(options);
    if (refusal !== undefined) throw hostedError("EMBEDDED_INVALID_ARGUMENT", refusal);
    const boundary = this.capture.seek;
    this.capture.seek = undefined;
    const { index, range, order, predicates } = this.source;
    const filtered = predicates.length > 0;
    const asked = canonicalJson({ table: this.table, index, order, filtered, asked: options });
    const page =
      boundary === undefined
        ? await this.capture.paginated(asked, () => this.inner.paginate(options))
        : await this.sought(boundary, options, asked);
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
   * A page run past a device's boundary. An index read seeks it (`Seek`): it reads the stages in
   * order, each lazily, and stops once the page is full, or for a pinned page once a row passes
   * the pin. A full page hands on its last row's key, and its successor seeks past that key as
   * this page sought past the boundary. A search has no index range to narrow: Convex caps the
   * rows it ranks, and its first run skips those before the boundary.
   *
   * A boundary row that still holds the values the cursor read stands at its exact key. One the
   * deployment no longer has there (deleted, or moved by a write) stands before every row holding
   * the values it named, since the key's creation time is the device's: its page may repeat a
   * row the page before it returned, and never skips one.
   */
  private async sought(
    boundary: Boundary,
    options: PaginationOptions,
    asked: string,
  ): Promise<PaginationResult<GenericDocument>> {
    const first = options.cursor === null;
    const { fields, near, key, exact } = await this.position(boundary);
    // Only a page's first run starts at its boundary; a later one's start is its predecessor's.
    this.capture.start = { cursor: null, near: near.slice().buffer };
    const rebuild = this.rebuild;
    if (rebuild === null) {
      return await this.capture.paginated(asked, async () => {
        if (!first) return await this.inner.paginate(options);
        const skip = await this.before(this.make(), fields, near);
        const read = await this.inner.paginate({ ...options, numItems: options.numItems + skip });
        return { ...read, page: read.page.slice(skip) };
      });
    }
    const from = options.cursor === null ? undefined : ProjectedQuery.at(options.cursor);
    const end =
      options.endCursor === undefined || options.endCursor === null
        ? undefined
        : ProjectedQuery.at(options.endCursor);
    const names = this.capture.reads
      ?.fields(this.table, this.source.index, Range.record(undefined))
      .slice(0, this.source.range.equal.length);
    if (names === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "An embedded boundary positions only a page's read.");
    const seek = Seek.open({
      at: from ?? new Position(key, exact),
      names,
      equal: this.source.range.equal,
      fields,
      range: this.source.range,
      order: this.source.order,
    });
    return await this.capture.paginated(asked, () =>
      this.staged(seek, rebuild, fields, options, end),
    );
  }

  /**
   * The page `options` asks of `seek`'s stages: read in order, each lazily, until the page holds
   * what it asks or, pinned at `end`, until a row passes it. A full page hands on its last row's
   * key; a pinned one its pin.
   *
   * An unpinned page stops where Convex's `queryPage` stops one (`Scan`): its rows are read
   * unfiltered, so each is counted before the read's filters test it.
   */
  private async staged(
    seek: Seek,
    rebuild: Rebuild,
    fields: readonly string[],
    options: PaginationOptions,
    end: Position | undefined,
  ): Promise<PaginationResult<GenericDocument>> {
    const rows: GenericDocument[] = [];
    const scan = new Scan<GenericDocument>(options, end !== undefined);
    const { predicates } = this.source;
    const pin = end === undefined ? undefined : { end, near: end.near(this.source.order) };
    const key = (row: GenericDocument) =>
      new Position(
        fields.map((field) => fieldValue(row, field)),
        true,
      );
    const page = (isDone: boolean, continueCursor: string): PaginationResult<GenericDocument> => ({
      page: rows,
      isDone,
      continueCursor,
      ...scan.split(rows.length, (row) => key(row).encode()),
    });
    for (const range of seek.stages())
      for await (const row of rebuild(range)) {
        if (!seek.past(row)) continue;
        if (pin !== undefined && this.past(row, fields, pin.near))
          return page(false, pin.end.encode());
        const last = scan.last;
        if (scan.spent && last !== undefined) return page(false, key(last).encode());
        scan.read(row);
        if (!predicates.every((test) => test(row))) continue;
        rows.push(row);
        if (end === undefined && rows.length >= options.numItems)
          return page(false, key(row).encode());
      }
    if (end !== undefined) return page(false, end.encode());
    scan.drained();
    const read = scan.cut ? scan.last : undefined;
    if (read !== undefined) return page(false, key(read).encode());
    const last = rows.at(-1);
    return page(true, (last === undefined ? seek.at : key(last)).encode());
  }

  /** The position a cursor of a page past a boundary names. */
  private static at(text: string): Position {
    const position = Position.decode(text);
    if (position === undefined)
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "A page cursor names no position past its boundary.",
      );
    return position;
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
   * The index fields this read walks, the key a boundary stands at in its order (a row sorts
   * after the boundary when `past` holds for it), and the leading values the boundary names.
   */
  private async position(boundary: Boundary): Promise<{
    fields: string[];
    near: Uint8Array;
    key: unknown[];
    exact: boolean;
  }> {
    const fields = this.capture.reads?.fields(this.table, this.source.index, this.source.range);
    if (fields === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "An embedded boundary positions only a page's read.");
    const { at, exact, key } = await this.bound(fields, boundary);
    const near = this.source.order === "asc" ? at : exact ? IndexKey.below(at) : IndexKey.above(at);
    return { fields: [...fields], near, key, exact };
  }

  private past(row: GenericDocument, fields: readonly string[], near: Uint8Array): boolean {
    const order = IndexKey.compare(
      IndexKey.encode(fields.map((field) => fieldValue(row, field))),
      near,
    );
    return this.source.order === "asc" ? order > 0 : order <= 0;
  }

  /**
   * The key `boundary` stands at past the range's equality prefix, whether it is a row's own, and
   * the leading values a seek fixes: the row's, else the boundary's up to the first field it does
   * not name. A device names every field, so a row that still holds them gives the same values
   * whether it stands at them or not, and every run of a chain seeks the same ranges.
   */
  private async bound(
    fields: readonly string[],
    boundary: Boundary,
  ): Promise<{ at: Uint8Array; exact: boolean; key: unknown[] }> {
    const named = new Map<string, unknown>(
      boundary.values.map((entry) => [
        entry.field,
        "value" in entry ? jsonToConvex(entry.value as JSONValue) : undefined,
      ]),
    );
    const key: unknown[] = [];
    for (const field of fields) {
      if (!named.has(field)) break;
      key.push(named.get(field));
    }
    const id = this.capture.normalizeId(this.table, boundary.rowId);
    const row = id === null ? null : await this.capture.row(this.table, id);
    if (
      row !== null &&
      boundary.values.every(({ field }) => Value.equal(fieldValue(row, field), named.get(field)))
    )
      return {
        at: IndexKey.encode(fields.map((field) => fieldValue(row, field))),
        exact: true,
        key: fields.map((field) => fieldValue(row, field)),
      };
    return { at: IndexKey.encode(key), exact: false, key };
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
