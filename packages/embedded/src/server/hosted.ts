import type {
  GenericDatabaseReader,
  GenericDataModel,
  GenericDocument,
  GenericTableInfo,
  OrderedQuery,
  PaginationOptions,
  PaginationResult,
  Query,
  QueryInitializer,
} from "convex/server";
import type { GenericId } from "convex/values";

import {
  assertReplicatedIndex,
  assertReplicatedTable,
  type EmbeddedSchemaPlacements,
} from "../schema/define";
import type { PatchValue, WriteCapture } from "./capture";

export type HostedReader = GenericDatabaseReader<GenericDataModel>;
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

/** A hosted row by its string id, or `null` when the id is not one of the table's. */
export async function row(
  db: HostedReader,
  table: string,
  id: string,
): Promise<GenericDocument | null> {
  const known = db.normalizeId(table, id);
  return known === null ? null : db.get(table, known);
}

/** The table and id an unqualified id addresses among `tables`, or `undefined`. */
export function locate(
  db: HostedReader,
  tables: readonly string[],
  id: string,
): { table: string; id: GenericId<string> } | undefined {
  for (const table of tables) {
    const known = db.normalizeId(table, id);
    if (known !== null) return { table, id: known };
  }
  return undefined;
}

export interface Projection {
  readonly placements: EmbeddedSchemaPlacements;
  /** Projects one hosted row to the replicated shape, `null` for a row that must not be seen. */
  project(table: string, row: GenericDocument | null): Promise<GenericDocument | null>;
  /** Projects a batch; a projection that records what it saw batches its lookups here. */
  projectRows(table: string, rows: GenericDocument[]): Promise<GenericDocument[]>;
}

/** The hosted query with every row it yields projected. */
export class ProjectedQuery implements HostedQuery {
  constructor(
    private readonly projection: Projection,
    private readonly table: string,
    private inner: HostedQuery,
  ) {}

  fullTableScan(): Query<GenericTableInfo> {
    return this.next(this.inner.fullTableScan());
  }

  withIndex(...args: Parameters<HostedQuery["withIndex"]>): Query<GenericTableInfo> {
    assertReplicatedIndex(this.projection.placements, this.table, args[0]);
    return this.next(this.inner.withIndex(...args));
  }

  withSearchIndex(
    ...args: Parameters<HostedQuery["withSearchIndex"]>
  ): OrderedQuery<GenericTableInfo> {
    return this.next(this.inner.withSearchIndex(...args));
  }

  order(order: "asc" | "desc"): OrderedQuery<GenericTableInfo> {
    return this.next(this.inner.order(order));
  }

  filter(predicate: Parameters<HostedQuery["filter"]>[0]): this {
    this.inner = this.inner.filter(predicate);
    return this;
  }

  async paginate(options: PaginationOptions): Promise<PaginationResult<GenericDocument>> {
    const page = await this.inner.paginate(options);
    return { ...page, page: await this.projection.projectRows(this.table, page.page) };
  }

  async collect(): Promise<GenericDocument[]> {
    return this.projection.projectRows(this.table, await this.inner.collect());
  }

  async take(n: number): Promise<GenericDocument[]> {
    return this.projection.projectRows(this.table, await this.inner.take(n));
  }

  async first(): Promise<GenericDocument | null> {
    return this.projection.project(this.table, await this.inner.first());
  }

  async unique(): Promise<GenericDocument | null> {
    return this.projection.project(this.table, await this.inner.unique());
  }

  async *[Symbol.asyncIterator](): AsyncIterator<GenericDocument> {
    for await (const row of this.inner) {
      const projected = await this.projection.project(this.table, row);
      if (projected !== null) yield projected;
    }
  }

  // Hosted queries narrow through one object; the projected one keeps its projection.
  private next(inner: Query<GenericTableInfo> | OrderedQuery<GenericTableInfo>): ProjectedQuery {
    return new ProjectedQuery(this.projection, this.table, inner as HostedQuery);
  }
}

/** The capture behind one replicated function's `ctx.db`: what its reads project through. */
export interface Capture extends Projection {
  readonly tableNames: string[];
  read(table: string, id: GenericId<string>): Promise<GenericDocument | null>;
  query(table: string): ProjectedQuery;
}

/** The `ctx.db` a replicated function sees: every read projected and recorded for replication. */
export class ProjectedReader implements HostedReader {
  constructor(
    protected readonly capture: Capture,
    protected readonly real: HostedReader,
    private readonly tables: readonly string[],
  ) {}

  get system(): HostedReader["system"] {
    return this.real.system;
  }

  normalizeId<T extends string>(table: T, id: string): GenericId<T> | null {
    return this.real.normalizeId(table, id);
  }

  async get(
    ...address: [id: GenericId<string>] | [table: string, id: GenericId<string>]
  ): Promise<GenericDocument | null> {
    const [table, id] = address.length === 2 ? address : this.address(address[0]);
    if (table === undefined || id === undefined) return null;
    assertReplicatedTable(this.capture.tableNames, table);
    return this.capture.read(table, id);
  }

  query(table: string): ProjectedQuery {
    return this.capture.query(table);
  }

  table(table: string): ProjectedTable {
    assertReplicatedTable(this.capture.tableNames, table);
    return new ProjectedTable(this.capture, this.real, table);
  }

  /** The table an unqualified id addresses, or none when no visible table claims it. */
  protected address(id: string): [table?: string, id?: GenericId<string>] {
    const known = locate(this.real, this.tables, id);
    return known === undefined ? [] : [known.table, known.id];
  }
}

/** One table of a projected reader. */
class ProjectedTable {
  constructor(
    protected readonly projection: Projection,
    protected readonly real: HostedReader,
    protected readonly table: string,
  ) {}

  async get(id: GenericId<string>): Promise<GenericDocument | null> {
    return this.projection.project(this.table, await this.real.get(this.table, id));
  }

  query(): HostedQuery {
    return new ProjectedQuery(this.projection, this.table, this.real.query(this.table));
  }
}

/** One table of a captured writer. */
export class CapturedTable extends ProjectedTable {
  constructor(
    private readonly capture: WriteCapture,
    real: HostedReader,
    table: string,
  ) {
    super(capture, real, table);
  }

  insert(value: GenericDocument): Promise<GenericId<string>> {
    return this.capture.insert(this.table, value);
  }

  patch(id: GenericId<string>, value: PatchValue<GenericDocument>): Promise<void> {
    return this.capture.patch(this.table, id, value);
  }

  replace(id: GenericId<string>, value: GenericDocument): Promise<void> {
    return this.capture.replace(this.table, id, value);
  }

  delete(id: GenericId<string>): Promise<void> {
    return this.capture.delete(this.table, id);
  }
}
