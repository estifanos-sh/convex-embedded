import type {
  GenericDocument,
  GenericTableInfo,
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
/** Rows a seek reads before it refuses: a boundary past them is not resolved in one run. */
export const SEEK_BOUND = 4_096;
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
  ) {}

  fullTableScan(): Query<GenericTableInfo> {
    return this.next((query) => query.fullTableScan());
  }

  withIndex(...args: Parameters<HostedQuery["withIndex"]>): Query<GenericTableInfo> {
    assertReplicatedIndex(this.capture.placements, this.table, args[0]);
    const range = this.capture.reads === undefined ? this.source.range : Range.record(args[1]);
    return this.next((query) => query.withIndex(...args), { index: args[0], range });
  }

  withSearchIndex(
    ...args: Parameters<HostedQuery["withSearchIndex"]>
  ): OrderedQuery<GenericTableInfo> {
    assertReplicatedIndex(this.capture.placements, this.table, args[0]);
    return this.next((query) => query.withSearchIndex(...args));
  }

  order(order: "asc" | "desc"): OrderedQuery<GenericTableInfo> {
    return this.next((query) => query.order(order), { order });
  }

  filter(predicate: Parameters<HostedQuery["filter"]>[0]): this {
    this.inner = this.inner.filter(predicate);
    const make = this.make;
    // Hosted queries narrow through one object; `filter` keeps the query's own type.
    this.make = () => make().filter(predicate) as HostedQuery;
    this.source.filtered = true;
    return this;
  }

  async paginate(options: PaginationOptions): Promise<PaginationResult<GenericDocument>> {
    const boundary = options.cursor === null ? this.capture.seek : undefined;
    if (boundary !== undefined) {
      this.capture.seek = undefined;
      return await this.seek(boundary);
    }
    const page = await this.inner.paginate(options);
    const measure = this.capture.measure;
    if (measure !== undefined) {
      this.capture.measure = undefined;
      this.capture.measured = await this.measured(page, measure);
    }
    const { index, range, order, filtered } = this.source;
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
   * Resolves `boundary` to the hosted cursor just past it in this query's order, answering an
   * empty page that ends there: a Convex cursor names a position only in the query that minted
   * it, and a function paginates once, so the run that seeks reads no page of its own. The rows
   * before the boundary are counted once, in order; a boundary past `SEEK_BOUND` of them is
   * refused.
   *
   * A boundary row that still holds the values the cursor read stands at its exact key. One the
   * deployment no longer has there (deleted, or moved by a write) stands before every row holding
   * the values it named, since the key's creation time is the device's: its page may repeat a
   * row the page before it returned, and never skips one.
   */
  private async seek(boundary: Boundary): Promise<PaginationResult<GenericDocument>> {
    const { fields, near } = await this.position(boundary);
    let before = 0;
    for await (const row of this.make()) {
      if (this.past(row, fields, near)) break;
      before += 1;
      if (before > SEEK_BOUND) {
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          `An embedded page's boundary lies past the ${SEEK_BOUND} rows one open reads to find it.`,
        );
      }
    }
    const cut = before === 0 ? null : await this.inner.paginate({ cursor: null, numItems: before });
    this.capture.start = { cursor: cut?.continueCursor ?? null, near: near.slice().buffer };
    return { page: [], isDone: cut?.isDone ?? false, continueCursor: cut?.continueCursor ?? "" };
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
  private async position(boundary: Boundary): Promise<{ fields: string[]; near: Uint8Array }> {
    const fields = this.capture.reads?.fields(this.table, this.source.index, this.source.range);
    if (fields === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "An embedded boundary positions only a page's read.");
    const { key, exact } = await this.bound(fields, boundary);
    const near =
      this.source.order === "asc" ? key : exact ? IndexKey.below(key) : IndexKey.above(key);
    return { fields: [...fields], near };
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
  ): Promise<{ key: Uint8Array; exact: boolean }> {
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
      return { key: IndexKey.encode(fields.map((field) => fieldValue(row, field))), exact: true };
    }
    const known = fields.findIndex((field) => !named.has(field));
    const prefix = known === -1 ? fields : fields.slice(0, known);
    return { key: IndexKey.encode(prefix.map((field) => named.get(field))), exact: false };
  }

  // Hosted queries narrow through one object; the projected one keeps its projection.
  private next(
    step: (query: HostedQuery) => Query<GenericTableInfo> | OrderedQuery<GenericTableInfo>,
    source: Partial<Source> = {},
  ): ProjectedQuery {
    const make = this.make;
    return new ProjectedQuery(
      this.capture,
      this.table,
      step(this.inner) as HostedQuery,
      () => step(make()) as HostedQuery,
      { ...this.source, ...source },
    );
  }
}
