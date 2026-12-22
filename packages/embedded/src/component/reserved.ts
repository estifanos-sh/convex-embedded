import type {
  DocumentByInfo,
  GenericTableInfo,
  IndexNames,
  IndexRange,
  IndexRangeBuilder,
  NamedIndex,
  NamedTableInfo,
  OrderedQuery,
  PaginationOptions,
  PaginationResult,
  Query,
  QueryInitializer,
} from "convex/server";
import type { DataModel, Doc, Id, TableNames } from "./_generated/dataModel";
import type { DatabaseReader } from "./_generated/server";
import { ReserveSpentError, spent } from "../lib/error";
import { LIMITS } from "../lib/limits";
import type { Usage } from "../lib/limit";
import { Meter } from "./meter";
import type { Reserved as Rule } from "../../../../docs/spec/runtime/limits/transactions.yaml";

/** {@link Rule} */
const READ: Partial<Usage> = {
  databaseQueries: 1,
  documentsRead: 1,
  bytesRead: LIMITS.documentBytes,
};

/** {@link Rule} */
export class Reserved implements DatabaseReader {
  #state: { kind: "first" } | { kind: "past" } = { kind: "first" };

  constructor(
    private readonly db: DatabaseReader,
    private readonly meter: Meter,
  ) {}

  get system(): DatabaseReader["system"] {
    return this.db.system;
  }

  /** {@link Rule} */
  passed(): void {
    this.#state = { kind: "past" };
  }

  /** {@link Rule} */
  static spent(this: void, error: unknown): undefined {
    if (error instanceof ReserveSpentError) return undefined;
    throw error;
  }

  /** {@link Rule} */
  async admit(documents: number): Promise<void> {
    if (this.#state.kind === "first") return;
    if (Meter.short(await this.meter.metrics(), Meter.times(READ, documents)) !== undefined)
      throw spent();
  }

  normalizeId<T extends TableNames>(table: T, id: string): Id<T> | null {
    return this.db.normalizeId(table, id);
  }

  get<T extends TableNames>(table: T, id: Id<T>): Promise<Doc<T> | null>;
  get<T extends TableNames>(id: Id<T>): Promise<Doc<T> | null>;
  async get<T extends TableNames>(...args: [T, Id<T>] | [Id<T>]): Promise<Doc<T> | null> {
    await this.admit(1);
    return args.length === 2 ? await this.db.get(args[0], args[1]) : await this.db.get(args[0]);
  }

  query<T extends TableNames>(table: T): QueryInitializer<NamedTableInfo<DataModel, T>> {
    return new Initial(this.db.query(table), this);
  }
}

/** {@link Rule} */
class Ordered<TI extends GenericTableInfo, Q extends OrderedQuery<TI>> implements OrderedQuery<TI> {
  constructor(
    protected inner: Q,
    protected readonly reserved: Reserved,
  ) {}

  filter(predicate: Parameters<OrderedQuery<TI>["filter"]>[0]): this {
    this.inner = this.inner.filter(predicate);
    return this;
  }

  async paginate(options: PaginationOptions): Promise<PaginationResult<DocumentByInfo<TI>>> {
    await this.reserved.admit(options.numItems);
    return await this.inner.paginate(options);
  }

  async collect(): Promise<DocumentByInfo<TI>[]> {
    return await this.take(Number.POSITIVE_INFINITY);
  }

  async take(n: number): Promise<DocumentByInfo<TI>[]> {
    const taken: DocumentByInfo<TI>[] = [];
    if (n <= 0) return taken;
    for await (const doc of this) {
      taken.push(doc);
      if (taken.length >= n) break;
    }
    return taken;
  }

  async first(): Promise<DocumentByInfo<TI> | null> {
    return (await this.take(1))[0] ?? null;
  }

  async unique(): Promise<DocumentByInfo<TI> | null> {
    await this.reserved.admit(2);
    return await this.inner.unique();
  }

  async *[Symbol.asyncIterator](): AsyncIterator<DocumentByInfo<TI>> {
    const stream = this.inner[Symbol.asyncIterator]();
    for (;;) {
      await this.reserved.admit(1);
      const step = await stream.next();
      if (step.done === true) return;
      yield step.value;
    }
  }
}

/** {@link Rule} */
class Indexed<TI extends GenericTableInfo, Q extends Query<TI>>
  extends Ordered<TI, Q>
  implements Query<TI>
{
  order(order: "asc" | "desc"): OrderedQuery<TI> {
    return new Ordered(this.inner.order(order), this.reserved);
  }
}

/** {@link Rule} */
class Initial<TI extends GenericTableInfo>
  extends Indexed<TI, QueryInitializer<TI>>
  implements QueryInitializer<TI>
{
  fullTableScan(): Query<TI> {
    return new Indexed(this.inner.fullTableScan(), this.reserved);
  }

  withIndex<IndexName extends IndexNames<TI>>(
    indexName: IndexName,
    indexRange?: (
      q: IndexRangeBuilder<DocumentByInfo<TI>, NamedIndex<TI, IndexName>>,
    ) => IndexRange,
  ): Query<TI> {
    return new Indexed(this.inner.withIndex(indexName, indexRange), this.reserved);
  }

  withSearchIndex(...args: Parameters<QueryInitializer<TI>["withSearchIndex"]>): OrderedQuery<TI> {
    return new Ordered(this.inner.withSearchIndex(...args), this.reserved);
  }
}
