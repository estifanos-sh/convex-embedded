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

import { ConvexError, jsonToConvex, type JSONValue } from "convex/values";

import { canonicalJson } from "../lib/hash";
import { Filter } from "../client/filter";
import { Value } from "../client/value";
import { Scan } from "../client/scan";
import { LIMITS } from "../lib/limits";
import { DocumentSize } from "../lib/size";
import { assertReplicatedIndex } from "../schema/define";
import { fieldValue } from "../schema/field";
import type { Capture } from "./capture";
import { IndexKey } from "./key";
import type { Boundary, Measured } from "./query";
import { Position } from "./position";
import { Range } from "./range";
import { Seek, type RangeCallback } from "./seek";
import { Watch } from "./watch";
import type { Again } from "../../../../docs/spec/fields/disclosure.yaml";
import type { Spent } from "../../../../docs/spec/queries/pagination.yaml";
import type { Sealed } from "../../../../docs/spec/sync/pages.yaml";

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
 * (`runtime/context/scheduler.ts`): a name or a reference carrying one, never a function handle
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
  steps: readonly unknown[];
}

/** Builds the query afresh over its index with `range` in place of the one it was given, unfiltered. */
type Rebuild = (range: RangeCallback) => HostedQuery;

/**
 * The hosted query with every row it yields projected through the capture, and the range it
 * read recorded among the query's reads.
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
      steps: [],
    },
    /** `null` for a search, whose order no index range bounds. */
    private rebuild: Rebuild | null = (range) =>
      make().withIndex("by_creation_time", range) as HostedQuery,
  ) {}

  fullTableScan(): Query<GenericTableInfo> {
    return this.next(
      (query) => query.fullTableScan(),
      { steps: [...this.source.steps, { scan: true }] },
      this.rebuild,
    );
  }

  withIndex(...args: Parameters<HostedQuery["withIndex"]>): Query<GenericTableInfo> {
    assertReplicatedIndex(this.capture.placements, this.table, args[0]);
    const range = this.capture.reads === undefined ? this.source.range : Range.record(args[1]);
    const make = this.make;
    const log: unknown[] = [];
    const callback = Watch.callback(args[1], log);
    const next = this.next(
      (query) => query.withIndex(args[0], callback),
      { index: args[0], range },
      (bound) => make().withIndex(args[0], bound) as HostedQuery,
    );
    return this.stepped(next, Watch.step("withIndex", args[0], log));
  }

  withSearchIndex(
    ...args: Parameters<HostedQuery["withSearchIndex"]>
  ): OrderedQuery<GenericTableInfo> {
    assertReplicatedIndex(this.capture.placements, this.table, args[0]);
    const versioned = this.capture.versioned(this.table, args[0], args[1]);
    if (versioned !== undefined)
      return this.stepped(
        this.next(() => versioned.again(), {}, null),
        Watch.step("search", args[0], [versioned.key]),
      );
    const log: unknown[] = [];
    const callback = Watch.callback(args[1], log);
    const next = this.next((query) => query.withSearchIndex(args[0], callback), {}, null);
    return this.stepped(next, Watch.step("search", args[0], log));
  }

  order(order: "asc" | "desc"): OrderedQuery<GenericTableInfo> {
    return this.next((query) => query.order(order), {
      order,
      steps: [...this.source.steps, { order }],
    });
  }

  filter(predicate: Parameters<HostedQuery["filter"]>[0]): this {
    this.inner = this.inner.filter(predicate);
    const make = this.make;
    this.make = () => make().filter(predicate);
    const serialized = Filter.serialize(predicate);
    const expression = Expression.decode(serialized);
    const test = (row: GenericDocument): boolean => {
      try {
        return expression.passes(row);
      } catch (error) {
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", errorMessage(error));
      }
    };
    this.source.predicates = [...this.source.predicates, test];
    this.source.steps = [...this.source.steps, { filter: serialized }];
    return this;
  }

  async paginate(options: PaginationOptions): Promise<PaginationResult<GenericDocument>> {
    const refusal = Scan.refusal(options);
    if (refusal !== undefined) throw hostedError("EMBEDDED_INVALID_ARGUMENT", refusal);
    const boundary = this.capture.seek;
    this.capture.seek = undefined;
    const { index, range, order, predicates } = this.source;
    const filtered = predicates.length > 0;
    const asked = this.asked({ paginate: options });
    const page =
      this.capture.reads === undefined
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
    const rows = await this.capture.documents(this.asked({ collect: true }), () =>
      this.inner.collect(),
    );
    return this.capture.projectRows(this.table, rows);
  }

  async take(n: number): Promise<GenericDocument[]> {
    const rows = await this.capture.documents(this.asked({ take: n }), () => this.inner.take(n));
    return this.capture.projectRows(this.table, rows);
  }

  async first(): Promise<GenericDocument | null> {
    const [row = null] = await this.capture.documents(this.asked({ first: true }), async () => {
      const first = await this.inner.first();
      return first === null ? [] : [first];
    });
    return this.capture.project(this.table, row);
  }

  /** Convex's `unique`, whose error it repeats. */
  async unique(): Promise<GenericDocument | null> {
    const rows = await this.capture.documents(this.asked({ take: 2 }), () => this.inner.take(2));
    const [first, second] = rows;
    if (first !== undefined && second !== undefined) {
      const ids = [first._id, second._id].map((id) => (typeof id === "string" ? id : ""));
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `unique() query returned more than one result from table ${this.table}:
 [${ids.join(", ")}, ...]`,
      );
    }
    return this.capture.project(this.table, first ?? null);
  }

  async *[Symbol.asyncIterator](): AsyncIterator<GenericDocument> {
    const inner = this.inner;
    for await (const row of this.capture.stream(this.asked({ walk: true }), () =>
      inner[Symbol.asyncIterator](),
    )) {
      const projected = await this.capture.project(this.table, row);
      if (projected !== null) yield projected;
    }
  }

  /**
   * A page's run. An index read seeks its start (`Seek`): the range's own start, the position its
   * cursor names, or a device's boundary: it reads the stages in order, each lazily, and stops once
   * the page is full, or for a pinned page once a row passes the pin. A full page hands on its last
   * row's key, and its successor seeks past that key as this page sought past its start. So a
   * page's run spends no Convex `paginate`, and one call runs as many pages as its limits hold. A
   * search has no index range to seek: it spends its call's one `paginate`, its first run past a
   * boundary skipping the rows Convex ranks before it.
   *
   * A boundary row that still holds the values the cursor read stands at its exact key. One the
   * deployment no longer has there (deleted, or moved by a write) stands before every row holding
   * the values it named, since the key's creation time is the device's: its page may repeat a
   * row the page before it returned, and never skips one.
   */
  private async sought(
    boundary: Boundary | undefined,
    options: PaginationOptions,
    asked: string,
  ): Promise<PaginationResult<GenericDocument>> {
    const first = options.cursor === null;
    const rebuild = this.rebuild;
    if (rebuild === null) {
      this.capture.journaled = true;
      if (boundary === undefined || !first)
        return await this.capture.paginated(asked, () => this.inner.paginate(options));
      const { fields, near } = await this.position(boundary);
      this.capture.start = { cursor: null, near: near.slice().buffer };
      return await this.capture.paginated(asked, async () => {
        const skip = await this.before(this.make(), fields, near);
        const read = await this.inner.paginate({ ...options, numItems: options.numItems + skip });
        return { ...read, page: read.page.slice(skip) };
      });
    }
    const refused = ProjectedQuery.sized(options.numItems);
    if (refused !== undefined) throw hostedError("EMBEDDED_INVALID_ARGUMENT", refused);
    const fields = this.fields();
    let at: Position;
    if (options.cursor !== null) at = await this.capture.bounds.position(options.cursor);
    else if (boundary === undefined) at = new Position([], false);
    else {
      // Only a page's first run starts at its boundary; a later one's start is its predecessor's.
      const { near, key, exact } = await this.position(boundary);
      this.capture.start = { cursor: null, near: near.slice().buffer };
      at = new Position(key, exact);
    }
    const end =
      options.endCursor === undefined || options.endCursor === null
        ? undefined
        : await this.capture.bounds.position(options.endCursor);
    const names = this.capture.reads
      ?.fields(this.table, this.source.index, Range.record(undefined))
      .slice(0, this.source.range.equal.length);
    if (names === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "An embedded page seeks only a page's read.");
    const seek = Seek.open({
      at,
      names,
      equal: this.source.range.equal,
      fields,
      range: this.source.range,
      order: this.source.order,
      ...(end === undefined ? {} : { end }),
    });
    return await this.capture.paginated(asked, () =>
      this.staged(seek, rebuild, fields, options, end),
    );
  }

  /**
   * The page `options` asks of `seek`'s stages: read in order, each lazily, until the page holds
   * what it asks or, pinned at `end`, until a row passes it. A full page hands on its last row's
   * key; a pinned one its pin, or, once its transaction could not take another row, its last
   * row's key: the page's tiling takes the rest as the next piece, so a held page that grew
   * between two runs splits rather than carry its run past Convex's limits (`rows.render`).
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
    /** {@link Sealed}: the cursor at `at`, beside the rows the page handed up to it. */
    const sealed = async (at: Position, handed: readonly GenericDocument[]): Promise<string> => {
      const cursor = await this.capture.bounds.cursor(at);
      this.capture.minted.push({
        cursor,
        table: this.table,
        fields: [...fields],
        rows: handed.flatMap(({ _id }) => (typeof _id === "string" ? [_id] : [])),
      });
      return cursor;
    };
    const page = async (
      isDone: boolean,
      at: Position,
    ): Promise<PaginationResult<GenericDocument>> => {
      const split = scan.middle === undefined ? undefined : key(scan.middle);
      const near = split?.near(this.source.order);
      return {
        page: rows,
        isDone,
        continueCursor: await sealed(at, rows),
        splitCursor:
          split === undefined || near === undefined
            ? null
            : await sealed(
                split,
                rows.filter((row) => !this.past(row, fields, near)),
              ),
        pageStatus: scan.status(rows.length),
      };
    };
    let idle: GenericDocument | undefined;
    /** {@link Spent} */
    const pinned = async (at: Position): Promise<PaginationResult<GenericDocument>> => {
      const rendered = await this.capture.projectRows(this.table, rows, true);
      const cut = rendered.length < rows.length;
      const last = rendered.length > 0 ? rows[rendered.length - 1] : cut ? idle : undefined;
      if (cut && last === undefined)
        throw new ConvexError({
          code: "EMBEDDED_INADMISSIBLE",
          refusal: "limitExceeded",
          message: "A page's first row could not be rendered within one transaction.",
        });
      rows.length = rendered.length;
      return await page(false, last === undefined ? at : key(last));
    };
    for (const range of seek.stages())
      for await (const row of rebuild(range)) {
        if (!seek.past(row)) continue;
        if (pin !== undefined && this.past(row, fields, pin.near)) return await pinned(pin.end);
        scan.read(row);
        this.capture.paged.documentsRead += 1;
        this.capture.paged.bytesRead += DocumentSize.value(row);
        if (predicates.every((test) => test(row))) {
          rows.push(row);
          if (end === undefined && rows.length >= options.numItems)
            return await page(false, key(row));
        } else if (rows.length === 0) idle = row;
        // Convex reads no further row once a page that is not full spent a limit, whether or not
        // the range holds one (`IndexRange::start_next`), so neither does its stream here.
        if (scan.spent) return await page(false, key(row));
      }
    if (end !== undefined) return await pinned(end);
    const last = rows.at(-1);
    return await page(true, last === undefined ? seek.at : key(last));
  }

  /**
   * Convex's refusal of a page size its `queryPage` refuses, as the device words it
   * (`crates/kernel/src/handlers/query.rs`), or `undefined` for one it reads.
   */
  private static sized(numItems: number): string | undefined {
    if (typeof numItems !== "number" || !(numItems >= 0))
      return `\`options.numItems\` must be a positive number. Received \`${String(numItems)}\`.`;
    if (!Number.isInteger(numItems)) return "paginate: n must be a non-negative integer";
    if (numItems === 0) return "Must request at least 1 document while paginating";
    if (numItems > LIMITS.documentsRead) return `Requested too many items: ${numItems}`;
    return undefined;
  }

  private stepped(query: ProjectedQuery, step: unknown): ProjectedQuery {
    query.source.steps = [...this.source.steps, step];
    return query;
  }

  /** {@link Again} */
  private asked(read: Record<string, unknown>): string {
    return canonicalJson({ table: this.table, steps: this.source.steps, read });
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
    const fields = this.fields();
    const { at, exact, key } = await this.bound(fields, boundary);
    const near = this.source.order === "asc" ? at : exact ? IndexKey.below(at) : IndexKey.above(at);
    return { fields, near, key, exact };
  }

  /** The index fields a page's read walks past its range's equality prefix. */
  private fields(): string[] {
    const fields = this.capture.reads?.fields(this.table, this.source.index, this.source.range);
    if (fields === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "An embedded page positions only a page's read.");
    return [...fields];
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
    if ("cursor" in boundary) {
      const { key, exact } = await this.capture.bounds.position(boundary.cursor);
      return { at: IndexKey.encode(key), exact, key: [...key] };
    }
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
