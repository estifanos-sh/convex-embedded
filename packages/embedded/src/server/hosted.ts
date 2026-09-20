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

import { assertReplicatedIndex, type EmbeddedSchemaPlacements } from "../schema/define";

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

/** One table of a projected reader. */
export class ProjectedTable {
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
