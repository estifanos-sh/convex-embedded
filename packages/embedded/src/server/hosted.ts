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

import { jsonToConvex } from "convex/values";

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
  Seeked,
  Position as PositionLaw,
  Answered,
} from "../../../../docs/spec/queries/pagination.yaml";
import type { Sealed } from "../../../../docs/spec/sync/pages.yaml";
import type { Scanned } from "../../../../docs/spec/runtime/client.yaml";
import type { Deployment } from "../../../../docs/spec/mutations/replay.yaml";

export type HostedQuery = QueryInitializer<GenericTableInfo>;

const TO_REFERENCE_PATH: unique symbol = Symbol.for("toReferencePath");
const FUNCTION_NAME: unique symbol = Symbol.for("functionName");
const CHILD_PREFIX = "_reference/childComponent/";
const COMPONENT_PREFIX = `${CHILD_PREFIX}embedded/`;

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

/** {@link Deployment} */
export function installedPath(reference: unknown): string | undefined {
  const path = referencePath(reference);
  return path?.startsWith(CHILD_PREFIX) && !path.startsWith(COMPONENT_PREFIX)
    ? path.slice(CHILD_PREFIX.length)
    : undefined;
}

interface Source {
  index: string;
  range: Range;
  order: "asc" | "desc";
  predicates: readonly ((row: GenericDocument) => boolean)[];
  read: readonly string[];
}

type Target =
  | { kind: "initial"; inner: HostedQuery; make: () => HostedQuery }
  | { kind: "indexed"; inner: Query<GenericTableInfo>; make: () => Query<GenericTableInfo> }
  | {
      kind: "ordered";
      inner: OrderedQuery<GenericTableInfo>;
      make: () => OrderedQuery<GenericTableInfo>;
    };

type Rebuild =
  | { kind: "indexed"; build: (range: RangeCallback) => Query<GenericTableInfo> }
  | { kind: "ordered"; build: (range: RangeCallback) => OrderedQuery<GenericTableInfo> };

export class ProjectedQuery implements HostedQuery {
  constructor(
    private readonly capture: Capture,
    private readonly table: string,
    private target: Target,
    private readonly source: Source = {
      index: "by_creation_time",
      range: Range.record(undefined),
      order: "asc",
      predicates: [],
      read: [],
    },
    private readonly rebuild: Rebuild | null = target.kind === "initial"
      ? {
          kind: "indexed",
          build: (range) => target.make().withIndex("by_creation_time", range),
        }
      : null,
  ) {}

  fullTableScan(): Query<GenericTableInfo> {
    if (this.target.kind !== "initial") this.invalidChain("fullTableScan");
    const { inner, make } = this.target;
    return this.next(
      { kind: "indexed", inner: inner.fullTableScan(), make: () => make().fullTableScan() },
      {},
      this.rebuild,
    );
  }

  withIndex(...args: Parameters<HostedQuery["withIndex"]>): Query<GenericTableInfo> {
    ensureReplicatedIndex(this.capture.placements, this.table, args[0]);
    if (this.target.kind !== "initial") this.invalidChain("withIndex", ...args);
    const range = this.capture.reads === undefined ? this.source.range : Range.record(args[1]);
    const { inner, make } = this.target;
    return this.next(
      {
        kind: "indexed",
        inner: inner.withIndex(args[0], args[1]),
        make: () => make().withIndex(args[0], args[1]),
      },
      { index: args[0], range },
      { kind: "indexed", build: (bound) => make().withIndex(args[0], bound) },
    );
  }

  withSearchIndex(
    ...args: Parameters<HostedQuery["withSearchIndex"]>
  ): OrderedQuery<GenericTableInfo> {
    ensureReplicatedIndex(this.capture.placements, this.table, args[0]);
    if (this.target.kind !== "initial") this.invalidChain("withSearchIndex", ...args);
    const { inner, make } = this.target;
    return this.next(
      {
        kind: "ordered",
        inner: inner.withSearchIndex(args[0], args[1]),
        make: () => make().withSearchIndex(args[0], args[1]),
      },
      {},
      null,
    );
  }

  order(order: "asc" | "desc"): OrderedQuery<GenericTableInfo> {
    if (this.target.kind === "ordered") this.invalidChain("order", order);
    const { inner, make } = this.target;
    const before = this.rebuild;
    const rebuilt: Rebuild | null =
      before === null
        ? null
        : before.kind === "indexed"
          ? { kind: "ordered", build: (range) => before.build(range).order(order) }
          : before;
    return this.next(
      { kind: "ordered", inner: inner.order(order), make: () => make().order(order) },
      { order },
      rebuilt,
    );
  }

  filter(predicate: Parameters<HostedQuery["filter"]>[0]): this {
    if (this.target.kind === "initial") {
      const { inner, make } = this.target;
      this.target = {
        kind: "initial",
        inner: inner.filter(predicate),
        make: () => make().filter(predicate),
      };
    } else if (this.target.kind === "indexed") {
      const { inner, make } = this.target;
      this.target = {
        kind: "indexed",
        inner: inner.filter(predicate),
        make: () => make().filter(predicate),
      };
    } else {
      const { inner, make } = this.target;
      this.target = {
        kind: "ordered",
        inner: inner.filter(predicate),
        make: () => make().filter(predicate),
      };
    }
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
            async () => await this.capture.paginated(() => this.target.inner.paginate(options)),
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
      await this.capture.turn.after(() => this.target.inner.collect()),
      this.#met,
    );
  }

  async take(n: number): Promise<GenericDocument[]> {
    return this.capture.projectRows(
      this.table,
      await this.capture.turn.after(() => this.target.inner.take(n)),
      this.#met,
    );
  }

  async first(): Promise<GenericDocument | null> {
    return this.capture.project(
      this.table,
      await this.capture.turn.after(() => this.target.inner.first()),
      this.#met,
    );
  }

  async unique(): Promise<GenericDocument | null> {
    const rows = await this.capture.turn.after(() => this.target.inner.take(2));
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
    const rows = this.target.inner[Symbol.asyncIterator]();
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
        return await this.capture.paginated(() => this.target.inner.paginate(options));
      const { fields, near, settled } = await this.position(boundary);
      this.capture.start({ cursor: null, near: near.slice().buffer });
      return await this.capture.paginated(async () => {
        const skip = await this.before(this.target.make(), fields, near, settled);
        const read = await this.target.inner.paginate({
          ...options,
          numItems: options.numItems + skip,
        });
        return { ...read, page: read.page.slice(skip) };
      });
    }
    const refused = ProjectedQuery.sized(options.numItems);
    if (refused !== undefined) throw hostedError("EMBEDDED_INVALID_ARGUMENT", refused);
    const fields = this.fields();
    let at: Position;
    let settled: string | undefined;
    if (options.cursor !== null) at = await this.capture.bounds.position(options.cursor);
    else if (boundary === undefined) at = new Position([], false);
    else {
      const placed = await this.position(boundary);
      this.capture.start({ cursor: null, near: placed.near.slice().buffer });
      at = new Position(placed.key, placed.exact);
      settled = placed.settled;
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
    return await this.capture.scanned(() =>
      this.staged(seek, rebuild, fields, options, end, settled),
    );
  }

  /** {@link Grown} */
  private async staged(
    seek: Seek,
    rebuild: Rebuild,
    fields: readonly string[],
    options: PaginationOptions,
    end: Position | undefined,
    settled: string | undefined,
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
                rows.filter((row) => !this.past(row, fields, near, undefined)),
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
    for (const range of seek.stages()) {
      this.capture.paged.databaseQueries += 1;
      for await (const row of rebuild.build(range)) {
        const bytes = DocumentSize.value(row);
        budget.read(bytes);
        const at = seek.key(row);
        if (!seek.past(at) || row._id === settled) continue;
        if (pin !== undefined && this.beyond(at, pin.near)) return pinned(pin.end);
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
    query: OrderedQuery<GenericTableInfo>,
    fields: readonly string[],
    near: Uint8Array,
    settled: string | undefined,
  ): Promise<number> {
    let rows = 0;
    for await (const row of query) {
      if (this.past(row, fields, near, settled)) break;
      rows += 1;
    }
    return rows;
  }

  /** {@link PositionLaw} */
  private async measured(
    page: PaginationResult<GenericDocument>,
    boundary: Boundary,
  ): Promise<Measured> {
    const { fields, near, settled } = await this.position(boundary);
    const rows = page.page.findIndex((row) => this.past(row, fields, near, settled));
    return rows === -1 ? { rows: page.page.length, reached: page.isDone } : { rows, reached: true };
  }

  /** {@link Seeked} */
  private async position(boundary: Boundary): Promise<{
    fields: string[];
    near: Uint8Array;
    key: unknown[];
    exact: boolean;
    settled: string | undefined;
  }> {
    const fields = this.fields();
    const { at, exact, key, settled } = await this.bound(fields, boundary);
    const near = this.source.order === "asc" ? at : exact ? IndexKey.below(at) : IndexKey.above(at);
    return { fields, near, key, exact, settled };
  }

  private fields(): string[] {
    const fields = this.capture.reads?.fields(this.table, this.source.index, this.source.range);
    if (fields === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "An embedded page positions only a page's read.");
    return [...fields];
  }

  /** {@link Seeked} */
  private past(
    row: GenericDocument,
    fields: readonly string[],
    near: Uint8Array,
    settled: string | undefined,
  ): boolean {
    if (settled !== undefined && row._id === settled) return false;
    return this.beyond(IndexKey.encode(fields.map((field) => fieldValue(row, field))), near);
  }

  /** {@link Seeked} */
  private beyond(at: Uint8Array, near: Uint8Array): boolean {
    const order = IndexKey.compare(at, near);
    return this.source.order === "asc" ? order > 0 : order <= 0;
  }

  /** {@link Seeked} */
  private async bound(
    fields: readonly string[],
    boundary: Boundary,
  ): Promise<{ at: Uint8Array; exact: boolean; key: unknown[]; settled: string | undefined }> {
    if ("cursor" in boundary) {
      const { key, exact } = await this.capture.bounds.position(boundary.cursor);
      return { at: IndexKey.encode(key), exact, key: [...key], settled: undefined };
    }
    const named = new Map<string, unknown>(
      boundary.values.map((entry) => [
        entry.field,
        "value" in entry ? jsonToConvex(Value.decodeJson(entry.value)) : undefined,
      ]),
    );
    if (!fields.every((field) => named.has(field)))
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "A page's boundary names its whole key.");
    const key = fields.map((field) => named.get(field));
    const id = this.capture.normalizeId(this.table, boundary.rowId);
    const row = id === null ? null : await this.capture.row(this.table, id);
    const unmoved =
      row !== null &&
      fields.every(
        (field) =>
          field === "_creationTime" || Value.equal(fieldValue(row, field), named.get(field)),
      );
    return {
      at: IndexKey.encode(key),
      exact: true,
      key,
      settled: unmoved ? (id ?? undefined) : undefined,
    };
  }

  private next(target: Target, source: Partial<Source>, rebuild: Rebuild | null): ProjectedQuery {
    return new ProjectedQuery(
      this.capture,
      this.table,
      target,
      { ...this.source, ...source },
      rebuild,
    );
  }

  private invalidChain(method: string, ...args: unknown[]): never {
    const fn: unknown = Reflect.get(this.target.inner, method);
    if (typeof fn === "function") fn.apply(this.target.inner, args);
    throw hostedError(
      "EMBEDDED_INVALID_ARGUMENT",
      "A query can only be chained once and can't be chained after iteration begins.",
    );
  }
}
