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

import { assertReplicatedIndex } from "../schema/define";
import type { Capture } from "./capture";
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

/**
 * The hosted query with every row it yields projected through the capture, and the range it
 * read recorded as a topic of the query's reads.
 */
export class ProjectedQuery implements HostedQuery {
  constructor(
    private readonly capture: Capture,
    private readonly table: string,
    private inner: HostedQuery,
    private readonly source: Source = {
      index: "by_creation_time",
      range: Range.record(undefined),
      order: "asc",
      filtered: false,
    },
  ) {}

  fullTableScan(): Query<GenericTableInfo> {
    return this.next(this.inner.fullTableScan());
  }

  withIndex(...args: Parameters<HostedQuery["withIndex"]>): Query<GenericTableInfo> {
    assertReplicatedIndex(this.capture.placements, this.table, args[0]);
    const range = this.capture.reads === undefined ? this.source.range : Range.record(args[1]);
    return this.next(this.inner.withIndex(...args), { index: args[0], range });
  }

  withSearchIndex(
    ...args: Parameters<HostedQuery["withSearchIndex"]>
  ): OrderedQuery<GenericTableInfo> {
    assertReplicatedIndex(this.capture.placements, this.table, args[0]);
    return this.next(this.inner.withSearchIndex(...args));
  }

  order(order: "asc" | "desc"): OrderedQuery<GenericTableInfo> {
    return this.next(this.inner.order(order), { order });
  }

  filter(predicate: Parameters<HostedQuery["filter"]>[0]): this {
    this.inner = this.inner.filter(predicate);
    this.source.filtered = true;
    return this;
  }

  async paginate(options: PaginationOptions): Promise<PaginationResult<GenericDocument>> {
    const page = await this.inner.paginate(options);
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

  // Hosted queries narrow through one object; the projected one keeps its projection.
  private next(
    inner: Query<GenericTableInfo> | OrderedQuery<GenericTableInfo>,
    source: Partial<Source> = {},
  ): ProjectedQuery {
    return new ProjectedQuery(this.capture, this.table, inner as HostedQuery, {
      ...this.source,
      ...source,
    });
  }
}
