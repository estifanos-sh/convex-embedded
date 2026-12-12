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

import { Filter } from "../client/filter";
import { Value } from "../client/value";
import { Scan } from "../client/scan";
import { LIMITS } from "../lib/limits";
import { DocumentSize } from "../lib/size";
import { ensureReplicatedIndex } from "../schema/define";
import { fieldValue } from "../schema/field";
import type { Capture } from "./capture";
import { IndexKey } from "./key";
import type { Boundary, Measured } from "./query";
import { Position } from "./position";
import { Range } from "./range";
import { Seek, type RangeCallback } from "./seek";
import type {
  Grown,
  Spent,
  Fixed,
  Seeked,
  Position as PositionLaw,
  Answered,
} from "../../../../docs/spec/queries/pagination.yaml";
import type { Sealed } from "../../../../docs/spec/sync/pages.yaml";
import type { Scanned } from "../../../../docs/spec/runtime/client.yaml";

export type HostedQuery = QueryInitializer<GenericTableInfo>;

const TO_REFERENCE_PATH: unique symbol = Symbol.for("toReferencePath");
const FUNCTION_NAME: unique symbol = Symbol.for("functionName");
const COMPONENT_PREFIX = "_reference/childComponent/embedded/";

export function referencePath(reference: unknown): string | undefined {
  if (typeof reference !== "object" || reference === null) return undefined;
  const path: unknown = Reflect.get(reference, TO_REFERENCE_PATH);
  return typeof path === "string" ? path : undefined;
}

export function applicationName(reference: unknown): string | undefined {
  if (typeof reference === "string")
    return reference.startsWith("function://") ? undefined : reference;
  if ((typeof reference !== "object" && typeof reference !== "function") || reference === null)
    return undefined;
  const name: unknown = Reflect.get(reference, FUNCTION_NAME);
  return typeof name === "string" ? name : undefined;
}

export function componentPath(reference: unknown): string | undefined {
  const path = referencePath(reference);
  return path?.startsWith(COMPONENT_PREFIX) ? path : undefined;
}

interface Source {
  index: string;
  range: Range;
  order: "asc" | "desc";
  predicates: readonly ((row: GenericDocument) => boolean)[];
  read: readonly string[];
}

type Rebuild = (range: RangeCallback) => HostedQuery;

export class ProjectedQuery implements HostedQuery {
  constructor(
    private readonly capture: Capture,
    private readonly table: string,
    private inner: HostedQuery,
    private make: () => HostedQuery,
    private readonly source: Source = {
      index: "by_creation_time",
      range: Range.record(undefined),
      order: "asc",
      predicates: [],
      read: [],
    },
    private rebuild: Rebuild | null = (range) =>
      make().withIndex("by_creation_time", range) as HostedQuery,
  ) {}

  fullTableScan(): Query<GenericTableInfo> {
    return this.next((query) => query.fullTableScan(), {}, this.rebuild);
  }

  withIndex(...args: Parameters<HostedQuery["withIndex"]>): Query<GenericTableInfo> {
    ensureReplicatedIndex(this.capture.placements, this.table, args[0]);
    const range = this.capture.reads === undefined ? this.source.range : Range.record(args[1]);
    const make = this.make;
    return this.next(
      (query) => query.withIndex(args[0], args[1]),
      { index: args[0], range },
      (bound) => make().withIndex(args[0], bound) as HostedQuery,
    );
  }

  withSearchIndex(
    ...args: Parameters<HostedQuery["withSearchIndex"]>
  ): OrderedQuery<GenericTableInfo> {
    ensureReplicatedIndex(this.capture.placements, this.table, args[0]);
    return this.next((query) => query.withSearchIndex(args[0], args[1]), {}, null);
  }

  order(order: "asc" | "desc"): OrderedQuery<GenericTableInfo> {
    return this.next((query) => query.order(order), { order });
  }

  filter(predicate: Parameters<HostedQuery["filter"]>[0]): this {
    this.inner = this.inner.filter(predicate);
    const make = this.make;
    this.make = () => make().filter(predicate);
    const encoded = Filter.encode(predicate);
    const expression = Expression.decode(encoded);
    const test = (row: GenericDocument): boolean => {
      try {
        return expression.passes(row);
      } catch (error) {
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", errorMessage(error));
      }
    };
    this.source.predicates = [...this.source.predicates, test];
    this.source.read = [...this.source.read, ...expression.fields];
    return this;
  }

  get #met(): string[] {
    return [...this.capture.indexed(this.table, this.source.index), ...this.source.read];
  }

  async paginate(options: PaginationOptions): Promise<PaginationResult<GenericDocument>> {
    const refusal = Scan.refusal(options);
    if (refusal !== undefined) throw hostedError("EMBEDDED_INVALID_ARGUMENT", refusal);
    const boundary = this.capture.seek();
    const { index, range, order, predicates } = this.source;
    const filtered = predicates.length > 0;
    const page =
      this.capture.reads === undefined
        ? await this.capture.turn.after(
            async () => await this.capture.paginated(() => this.inner.paginate(options)),
          )
        : await this.capture.turn.after(() => this.sought(boundary, options));
    const measure = this.capture.measure();
    if (measure !== undefined) this.capture.count(await this.measured(page, measure));
    this.capture.reads?.range(this.table, index, range, {
      order,
      rows: page.page,
      isDone: page.isDone,
      filtered,
    });
    return { ...page, page: await this.capture.projectRows(this.table, page.page, this.#met) };
  }

  async collect(): Promise<GenericDocument[]> {
    return await this.capture.projectRows(
      this.table,
      await this.capture.turn.after(() => this.inner.collect()),
      this.#met,
    );
  }

  async take(n: number): Promise<GenericDocument[]> {
    return this.capture.projectRows(
      this.table,
      await this.capture.turn.after(() => this.inner.take(n)),
      this.#met,
    );
  }

  async first(): Promise<GenericDocument | null> {
    return this.capture.project(
      this.table,
      await this.capture.turn.after(() => this.inner.first()),
      this.#met,
    );
  }

  async unique(): Promise<GenericDocument | null> {
    const rows = await this.capture.turn.after(() => this.inner.take(2));
    const [first, second] = rows;
    if (first !== undefined && second !== undefined) {
      const ids = [first._id, second._id].map((id) => (typeof id === "string" ? id : ""));
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `unique() query returned more than one result from table ${this.table}:
 [${ids.join(", ")}, ...]`,
      );
    }
    return this.capture.project(this.table, first ?? null, this.#met);
  }

  async *[Symbol.asyncIterator](): AsyncIterator<GenericDocument> {
    const rows = this.inner[Symbol.asyncIterator]();
    let open = true;
    try {
      for (;;) {
        open = false;
        const step = await this.capture.turn.after(() => rows.next());
        if (step.done === true) return;
        open = true;
        const projected = await this.capture.project(this.table, step.value, this.#met);
        if (projected !== null) yield projected;
      }
    } finally {
      if (open) await this.capture.turn.after(async () => await rows.return?.());
    }
  }

  /** {@link Seeked} */
  private async sought(
    boundary: Boundary | undefined,
    options: PaginationOptions,
  ): Promise<PaginationResult<GenericDocument>> {
    const first = options.cursor === null;
    const rebuild = this.rebuild;
    if (rebuild === null) {
      this.capture.journal();
      if (boundary === undefined || !first)
        return await this.capture.paginated(() => this.inner.paginate(options));
      const { fields, near } = await this.position(boundary);
      this.capture.start({ cursor: null, near: near.slice().buffer });
      return await this.capture.paginated(async () => {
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
      const { near, key, exact } = await this.position(boundary);
      this.capture.start({ cursor: null, near: near.slice().buffer });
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
    return await this.capture.paginated(() => this.staged(seek, rebuild, fields, options, end));
  }

  /** {@link Grown} */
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
    /** {@link Sealed} */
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
    /** {@link Spent} */
    const pinned = async (at: Position): Promise<PaginationResult<GenericDocument>> => {
      const last = rows.at(-1);
      return await page(false, last === undefined ? at : key(last));
    };
    const budget = await this.capture.walk(this.table);
    for (const range of seek.stages())
      for await (const row of rebuild(range)) {
        const bytes = DocumentSize.value(row);
        budget.read(bytes);
        if (!seek.past(row)) continue;
        if (pin !== undefined && this.past(row, fields, pin.near)) return pinned(pin.end);
        scan.read(row, bytes);
        this.capture.paged.documentsRead += 1;
        this.capture.paged.bytesRead += bytes;
        if (predicates.every((test) => test(row))) {
          rows.push(row);
          budget.take(this.table, typeof row._id === "string" ? row._id : "", bytes);
          if (end === undefined && rows.length >= options.numItems)
            return await page(false, key(row));
        }
        /** {@link Scanned} */
        if (scan.spent) return await page(false, key(row));
        if (budget.spent) {
          scan.cut = true;
          return await page(false, key(row));
        }
      }
    if (end !== undefined) return pinned(end);
    const last = rows.at(-1);
    return await page(true, last === undefined ? seek.at : key(last));
  }

  /** {@link Answered} */
  private static sized(numItems: number): string | undefined {
    if (typeof numItems !== "number" || numItems < 0)
      return `\`options.numItems\` must be a positive number. Received \`${String(numItems)}\`.`;
    if (!Number.isFinite(numItems))
      return "Invalid arguments for `queryPage`: invalid type: null, expected usize";
    if (!Number.isInteger(numItems))
      return `Invalid arguments for \`queryPage\`: invalid type: floating point \`${numItems}\`, expected usize`;
    if (numItems === 0) return "Must request at least 1 document while paginating";
    if (numItems > LIMITS.documentsRead) return `Requested too many items: ${numItems}`;
    return undefined;
  }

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

  /** {@link PositionLaw} */
  private async measured(
    page: PaginationResult<GenericDocument>,
    boundary: Boundary,
  ): Promise<Measured> {
    const { fields, near } = await this.position(boundary);
    const rows = page.page.findIndex((row) => this.past(row, fields, near));
    return rows === -1 ? { rows: page.page.length, reached: page.isDone } : { rows, reached: true };
  }

  /** {@link Seeked} */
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

  /** {@link Fixed} */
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
