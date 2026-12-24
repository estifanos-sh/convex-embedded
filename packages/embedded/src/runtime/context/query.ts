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
import type { JSONValue } from "convex/values";

import { record } from "../../lib/record";
import { Op } from "./port";
import { captured, present } from "./values";
import type { Turn } from "./turn";
import type { Rebuilt, Unreturned } from "../../../../../docs/spec/queries/watches.yaml";
import type { Ahead, Built } from "../../../../../docs/spec/runtime/shim.yaml";

/** {@link Built} {@link Ahead} {@link Rebuilt} */

const MAX_QUERY_OPERATORS = 256;
const FILTERS = new FilterBuilder(Expression.serialize);

type Source =
  | { type: "FullTableScan"; tableName: string; order: "asc" | "desc" | null }
  | {
      type: "IndexRange";
      indexName: string;
      range: RangeBound[];
      order: "asc" | "desc" | null;
    }
  | { type: "Search"; indexName: string; filters: SearchFilter[] };

type Operator = { filter: JSONValue } | { limit: JSONValue };

type Serialized = {
  source: Source;
  operators: Operator[];
};

/** {@link Ahead} */
interface Streamed {
  readonly kind: "streamed";
  readonly stream: JSONValue;
  rows: unknown[];
  at: number;
  /** {@link Ahead} */
  ended: boolean;
}

type QueryState =
  | { kind: "planned"; query: Serialized }
  | Streamed
  | { kind: "closed" }
  | { kind: "consumed" };

/** {@link Built} */
export class QueryInitializer {
  constructor(
    private readonly port: Turn,
    private readonly table: string,
  ) {}

  withIndex(indexName: string, range?: (q: RangeBuilder) => RangeBuilder): Query {
    required(indexName, 1, "withIndex", "indexName");
    let builder = new RangeBuilder();
    if (range !== undefined) builder = range(builder);
    return new Query(this.port, {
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
    return new Query(this.port, {
      source: {
        type: "Search",
        indexName: `${this.table}.${indexName}`,
        filters: filter(new SearchBuilder()).export(),
      },
      operators: [],
    });
  }

  fullTableScan(): Query {
    return new Query(this.port, {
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

/** {@link Built} */
export class Query implements AsyncIterableIterator<unknown> {
  private state: QueryState;
  private readonly table: string;

  constructor(
    private readonly port: Turn,
    query: Serialized,
  ) {
    this.state = { kind: "planned", query };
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
    return new Query(this.port, query);
  }

  filter(predicate: (q: FilterBuilder) => unknown): Query {
    required(predicate, 1, "filter", "predicate");
    const query = this.take_();
    if (query.operators.length >= MAX_QUERY_OPERATORS) {
      throw new Error(`Can't construct query with more than ${MAX_QUERY_OPERATORS} operators`);
    }
    query.operators.push({ filter: Expression.serialize(predicate(FILTERS)) });
    return new Query(this.port, query);
  }

  limit(n: unknown): Query {
    required(n, 1, "limit", "n");
    const query = this.take_();
    query.operators.push({ limit: captured(n) });
    return new Query(this.port, query);
  }

  [Symbol.asyncIterator](): AsyncIterableIterator<unknown> {
    this.start();
    return this;
  }

  async next(): Promise<IteratorResult<unknown>> {
    if (this.state.kind === "closed" || this.state.kind === "consumed") {
      closed(this.state.kind);
    }
    const executing = this.state.kind === "planned" ? this.start() : this.state;
    if (executing.at === executing.rows.length && !executing.ended)
      await this.read(executing, false);
    if (executing.at === executing.rows.length) {
      this.port.sync(Op.cleanup, { stream: executing.stream });
      this.state = { kind: "consumed" };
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
    return await this.port.read(Op.page, {
      query,
      ...present("cursor", fields.cursor),
      endCursor: captured(fields.endCursor ?? null),
      pageSize: numItems,
      maximumRowsRead: captured(fields.maximumRowsRead ?? null),
      ...present("maximumBytesRead", fields.maximumBytesRead),
    });
  }

  collect(): Promise<unknown[]> {
    return this.collected(false);
  }

  /** {@link Unreturned} */
  private async collected(unique: boolean): Promise<unknown[]> {
    if (this.state.kind === "closed" || this.state.kind === "consumed") closed(this.state.kind);
    const executing = this.start();
    await this.read(executing, true, unique);
    const out = executing.rows;
    while (!executing.ended) {
      await this.read(executing, true);
      for (const row of executing.rows) out.push(row);
    }
    this.state = { kind: "consumed" };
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
    const rows = await this.limit(2).collected(true);
    const [first, second] = rows;
    if (first === undefined) return null;
    if (second !== undefined) {
      throw new Error(`unique() query returned more than one result from table ${this.table}:
 [${String(record(first)?._id)}, ${String(record(second)?._id)}, ...]`);
    }
    return first;
  }

  /** {@link Ahead} */
  private async read(executing: Streamed, all: boolean, unique = false): Promise<void> {
    const answer = record(
      await this.port.read(Op.next, {
        stream: executing.stream,
        all,
        ...(unique ? { unique } : {}),
      }),
    );
    executing.rows = Array.isArray(answer?.rows) ? answer.rows : [];
    executing.at = 0;
    executing.ended = answer?.done === true;
  }

  private take_(): Serialized {
    if (this.state.kind !== "planned") {
      throw new Error(
        "A query can only be chained once and can't be chained after iteration begins.",
      );
    }
    const { query } = this.state;
    this.state = { kind: "closed" };
    return query;
  }

  private start(): Streamed {
    if (this.state.kind === "streamed") {
      throw new Error("Iteration can only begin on a query once.");
    }
    if (this.state.kind === "closed" || this.state.kind === "consumed") closed(this.state.kind);
    const stream = captured(this.port.sync(Op.stream, { query: this.state.query }));
    const executing: Streamed = { kind: "streamed", stream, rows: [], at: 0, ended: false };
    this.state = executing;
    return executing;
  }

  private close(): void {
    if (this.state.kind === "streamed") {
      const { stream, rows, at } = this.state;
      this.port.sync(Op.cleanup, { stream, unread: rows.length - at });
    }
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
