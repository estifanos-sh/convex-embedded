import {
  Expression,
  FilterBuilder,
  natural,
  RangeBuilder,
  required,
  SearchBuilder,
  type RangeBound,
  type SearchFilter,
} from "./expression";
import { record } from "../../lib/record";
import type { Disclosing } from "./disclosing";
import { Op, type Port } from "./port";

/**
 * A query as Convex's `QueryInitializerImpl` and `QueryImpl` run it (`convex/server/impl/
 * query_impl.ts`, convex 1.47, Apache-2.0), with their texts and their one-use chaining. A port
 * call answers every row the core has read for the stream, a chunk that doubles as an iteration
 * asks past it, and `collect`, `take`, `first` and `unique` ask for the rest at once, as Convex's
 * own executor reads ahead of its `queryStreamNext`: a row costs no crossing of its own, and the
 * rows a call answered are disclosed together. `paginate` reads a page in one.
 */

const MAX_QUERY_OPERATORS = 256;
const FILTERS = new FilterBuilder(Expression.serialize);

type Source =
  | { type: "FullTableScan"; tableName: string; order: "asc" | "desc" | null }
  | {
      type: "IndexRange";
      indexName: string;
      range: readonly RangeBound[];
      order: "asc" | "desc" | null;
    }
  | { type: "Search"; indexName: string; filters: readonly SearchFilter[] };

type Operator = { filter: unknown } | { limit: unknown };

interface Serialized {
  source: Source;
  operators: Operator[];
}

/** A stream being read: the rows its last port call answered, how far the handler took them. */
interface Executing {
  readonly kind: "executing";
  readonly stream: unknown;
  rows: unknown[];
  at: number;
  /** Whether the core answered the stream's last rows, and closed it. */
  ended: boolean;
}

type QueryState =
  | { kind: "preparing"; query: Serialized }
  | Executing
  | { kind: "closed" }
  | { kind: "consumed" };

/** `ctx.db.query(table)`: the query before its source is chosen. */
export class QueryInitializer {
  constructor(
    private readonly port: Port,
    private readonly table: string,
    private readonly disclosing?: Disclosing,
  ) {}

  withIndex(indexName: string, range?: (q: RangeBuilder) => RangeBuilder): Query {
    required(indexName, 1, "withIndex", "indexName");
    let builder = new RangeBuilder();
    if (range !== undefined) builder = range(builder);
    return new Query(this.port, this.disclosing, {
      source: {
        type: "IndexRange",
        indexName: `${this.table}.${indexName}`,
        range: builder.export(),
        order: null,
      },
      operators: [],
    });
  }

  withSearchIndex(indexName: string, filter: (q: SearchBuilder) => SearchBuilder): Query {
    required(indexName, 1, "withSearchIndex", "indexName");
    required(filter, 2, "withSearchIndex", "searchFilter");
    return new Query(this.port, this.disclosing, {
      source: {
        type: "Search",
        indexName: `${this.table}.${indexName}`,
        filters: filter(new SearchBuilder()).export(),
      },
      operators: [],
    });
  }

  fullTableScan(): Query {
    return new Query(this.port, this.disclosing, {
      source: { type: "FullTableScan", tableName: this.table, order: null },
      operators: [],
    });
  }

  order(order: "asc" | "desc"): Query {
    return this.fullTableScan().order(order);
  }

  async count(): Promise<unknown> {
    return await this.port.read(Op.count, { table: this.table });
  }

  filter(predicate: (q: FilterBuilder) => unknown): Query {
    return this.fullTableScan().filter(predicate);
  }

  limit(n: number): Query {
    return this.fullTableScan().limit(n);
  }

  collect(): Promise<unknown[]> {
    return this.fullTableScan().collect();
  }

  take(n: number): Promise<unknown[]> {
    return this.fullTableScan().take(n);
  }

  paginate(options: unknown): Promise<unknown> {
    return this.fullTableScan().paginate(options);
  }

  first(): Promise<unknown> {
    return this.fullTableScan().first();
  }

  unique(): Promise<unknown> {
    return this.fullTableScan().unique();
  }

  [Symbol.asyncIterator](): AsyncIterableIterator<unknown> {
    return this.fullTableScan()[Symbol.asyncIterator]();
  }
}

/** A query with its source chosen, chained once and read once. */
export class Query implements AsyncIterableIterator<unknown> {
  private state: QueryState;
  private readonly table: string;

  constructor(
    private readonly port: Port,
    private readonly disclosing: Disclosing | undefined,
    query: Serialized,
  ) {
    this.state = { kind: "preparing", query };
    this.table =
      query.source.type === "FullTableScan"
        ? query.source.tableName
        : (query.source.indexName.split(".")[0] ?? "");
  }

  order(order: "asc" | "desc"): Query {
    required(order, 1, "order", "order");
    const query = this.take_();
    if (query.source.type === "Search") {
      throw new Error(
        "Search queries must always be in relevance order. Can not set order manually.",
      );
    }
    if (query.source.order !== null) {
      throw new Error("Queries may only specify order at most once");
    }
    query.source.order = order;
    return new Query(this.port, this.disclosing, query);
  }

  filter(predicate: (q: FilterBuilder) => unknown): Query {
    required(predicate, 1, "filter", "predicate");
    const query = this.take_();
    if (query.operators.length >= MAX_QUERY_OPERATORS) {
      throw new Error(`Can't construct query with more than ${MAX_QUERY_OPERATORS} operators`);
    }
    query.operators.push({ filter: Expression.serialize(predicate(FILTERS)) });
    return new Query(this.port, this.disclosing, query);
  }

  limit(n: unknown): Query {
    required(n, 1, "limit", "n");
    const query = this.take_();
    query.operators.push({ limit: n });
    return new Query(this.port, this.disclosing, query);
  }

  [Symbol.asyncIterator](): AsyncIterableIterator<unknown> {
    this.start();
    return this;
  }

  async next(): Promise<IteratorResult<unknown>> {
    if (this.state.kind === "closed" || this.state.kind === "consumed") {
      closed(this.state.kind);
    }
    const executing = this.state.kind === "preparing" ? this.start() : this.state;
    if (executing.at === executing.rows.length && !executing.ended)
      await this.read(executing, false);
    if (executing.at === executing.rows.length) {
      this.close();
      return { done: true, value: undefined };
    }
    const value = executing.rows[executing.at];
    executing.at += 1;
    return { done: false, value };
  }

  return(): Promise<IteratorResult<unknown>> {
    this.close();
    return Promise.resolve({ done: true, value: undefined });
  }

  [Symbol.asyncDispose](): Promise<void> {
    this.close();
    return Promise.resolve();
  }

  async paginate(options: unknown): Promise<unknown> {
    required(options, 1, "paginate", "options");
    const fields = record(options) ?? {};
    const { numItems } = fields;
    if (typeof numItems !== "number" || numItems < 0) {
      throw new Error(
        `\`options.numItems\` must be a positive number. Received \`${String(numItems)}\`.`,
      );
    }
    const query = this.take_();
    const page = await this.port.read(Op.page, {
      query,
      cursor: fields.cursor,
      endCursor: fields.endCursor ?? null,
      pageSize: numItems,
      maximumRowsRead: fields.maximumRowsRead ?? null,
      maximumBytesRead: fields.maximumBytesRead,
    });
    const { unbuilt, ...held } = record(page) ?? {};
    if (this.disclosing === undefined || !Array.isArray(held.page)) return held;
    return { ...held, page: this.disclosing.rows(this.table, held.page, unbuilt) };
  }

  async collect(): Promise<unknown[]> {
    if (this.state.kind === "closed" || this.state.kind === "consumed") closed(this.state.kind);
    const executing = this.start();
    await this.read(executing, true);
    const out = executing.rows;
    while (!executing.ended) {
      await this.read(executing, true);
      for (const row of executing.rows) out.push(row);
    }
    this.close();
    return out;
  }

  async take(n: unknown): Promise<unknown[]> {
    required(n, 1, "take", "n");
    natural(n, 1, "take", "n");
    return this.limit(n).collect();
  }

  async first(): Promise<unknown> {
    const [first] = await this.take(1);
    return first ?? null;
  }

  async unique(): Promise<unknown> {
    const rows = await this.take(2);
    const [first, second] = rows;
    if (first === undefined) return null;
    if (second !== undefined) {
      throw new Error(`unique() query returned more than one result from table ${this.table}:
 [${String(record(first)?._id)}, ${String(record(second)?._id)}, ...]`);
    }
    return first;
  }

  /**
   * The stream's next rows, as the handler receives them: each holding its collaborative fields
   * built on first read, in every row the call answered.
   */
  private async read(executing: Executing, all: boolean): Promise<void> {
    const answer = record(await this.port.read(Op.next, { stream: executing.stream, all }));
    const rows = Array.isArray(answer?.rows) ? answer.rows : [];
    executing.rows =
      this.disclosing === undefined
        ? rows
        : this.disclosing.rows(this.table, rows, answer?.unbuilt);
    executing.at = 0;
    executing.ended = answer?.done === true;
  }

  private take_(): Serialized {
    if (this.state.kind !== "preparing") {
      throw new Error(
        "A query can only be chained once and can't be chained after iteration begins.",
      );
    }
    const { query } = this.state;
    this.state = { kind: "closed" };
    return query;
  }

  private start(): Executing {
    if (this.state.kind === "executing") {
      throw new Error("Iteration can only begin on a query once.");
    }
    if (this.state.kind === "closed" || this.state.kind === "consumed") closed(this.state.kind);
    const stream = this.port.sync(Op.stream, { query: this.state.query });
    const executing: Executing = { kind: "executing", stream, rows: [], at: 0, ended: false };
    this.state = executing;
    return executing;
  }

  private close(): void {
    if (this.state.kind === "executing" && !this.state.ended)
      this.port.sync(Op.cleanup, { stream: this.state.stream });
    this.state = { kind: "consumed" };
  }
}

function closed(kind: "closed" | "consumed"): never {
  throw new Error(
    kind === "consumed"
      ? "This query is closed and can't emit any more values."
      : "This query has been chained with another operator and can't be reused.",
  );
}
