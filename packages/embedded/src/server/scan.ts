import type {
  GenericDocument,
  GenericTableInfo,
  OrderedQuery,
  PaginationOptions,
  PaginationResult,
  Query,
  QueryInitializer,
} from "convex/server";

import type { JSONValue } from "convex/values";

import { Filter } from "../client/filter";
import { reach } from "../contract/reach";
import { mistaken } from "../lib/error";
import { Forwarded } from "../lib/forwarded";
import { Expression } from "./expression";
import { paged } from "../runtime/context/values";
import { ensureReplicatedIndex } from "../schema/define";
import { Range } from "./range";
import type { Found, Reader, Source } from "./reader";
import type { Unreturned } from "../../../../docs/spec/sync/pages.yaml";
import type { Superseded as SupersededLaw } from "../../../../docs/spec/sync/peers.yaml";

type Chain =
  | QueryInitializer<GenericTableInfo>
  | Query<GenericTableInfo>
  | OrderedQuery<GenericTableInfo>;

/** {@link Unreturned} */
export class Scan implements QueryInitializer<GenericTableInfo> {
  constructor(
    private readonly reader: Reader,
    private readonly table: string,
    private inner: Chain,
    private source: Source = { index: "by_creation_time", range: new Range(), filtered: false },
  ) {}

  fullTableScan(): Query<GenericTableInfo> {
    return this.#next(this.#initial.fullTableScan());
  }

  withIndex(
    ...args: Parameters<QueryInitializer<GenericTableInfo>["withIndex"]>
  ): Query<GenericTableInfo> {
    ensureReplicatedIndex(this.reader.installation.placements, this.table, args[0]);
    const initial = this.#initial;
    const { range, result } = Range.forwarded(args[1], (callback) =>
      initial.withIndex(args[0], callback),
    );
    return this.#next(result, { index: args[0], range, filtered: false });
  }

  withSearchIndex(
    ...args: Parameters<QueryInitializer<GenericTableInfo>["withSearchIndex"]>
  ): OrderedQuery<GenericTableInfo> {
    ensureReplicatedIndex(this.reader.installation.placements, this.table, args[0]);
    return this.#next(this.#initial.withSearchIndex(...args));
  }

  order(order: "asc" | "desc"): OrderedQuery<GenericTableInfo> {
    if (!("order" in this.inner)) throw mistaken(reach("chained", ""));
    return this.#next(this.inner.order(order));
  }

  filter(predicate: Parameters<OrderedQuery<GenericTableInfo>["filter"]>[0]): this {
    const { inner } = this;
    if (this.reader.watching) {
      /** {@link SupersededLaw} */
      const { value, result } = new Forwarded<JSONValue>(
        "A filter's predicate must return an expression or a value.",
      ).call(predicate, (forwarded) => inner.filter(forwarded), Filter.decode);
      const read = [...(this.source.read ?? []), ...Expression.decode(value).fields];
      this.source = { ...this.source, read };
      this.inner = result;
    } else this.inner = inner.filter(predicate);
    this.source = { ...this.source, filtered: true };
    return this;
  }

  async paginate(asked: PaginationOptions): Promise<PaginationResult<GenericDocument>> {
    const options = paged(asked);
    const page = await this.inner.paginate(options);
    this.reader.paginated(this.table, this.source, page);
    return { ...page, page: page.page.map((row) => this.#noted(row)) };
  }

  async collect(): Promise<GenericDocument[]> {
    return (await this.inner.collect()).map((row) => this.#noted(row));
  }

  async take(n: number): Promise<GenericDocument[]> {
    return (await this.inner.take(n)).map((row) => this.#noted(row));
  }

  async first(): Promise<GenericDocument | null> {
    const row = await this.inner.first();
    return row === null ? null : this.reader.handed(this.#noted(row));
  }

  async unique(): Promise<GenericDocument | null> {
    let row: GenericDocument | null;
    try {
      row = await this.inner.unique();
    } catch (error) {
      this.reader.missed("scan");
      throw error;
    }
    return row === null ? null : this.reader.handed(this.#noted(row, "unique"));
  }

  async *[Symbol.asyncIterator](): AsyncIterator<GenericDocument> {
    for await (const row of this.inner) yield this.reader.handed(this.#noted(row));
  }

  #noted(row: GenericDocument, found: Found = "scan"): GenericDocument {
    return this.reader.note(this.table, row, found, () => [
      ...(this.reader.installation.indexes.get(this.table)?.get(this.source.index) ?? []),
      ...(this.source.read ?? []),
    ]);
  }

  get #initial(): QueryInitializer<GenericTableInfo> {
    if (!("fullTableScan" in this.inner)) throw mistaken(reach("chained", ""));
    return this.inner;
  }

  #next(inner: Chain, source: Source = this.source): Scan {
    return new Scan(this.reader, this.table, inner, source);
  }
}
