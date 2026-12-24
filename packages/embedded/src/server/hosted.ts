import type {
  GenericDocument,
  GenericTableInfo,
  OrderedQuery,
  PaginationOptions,
  PaginationResult,
  Query,
  QueryInitializer,
} from "convex/server";
import { caught, errorMessage, hostedError, mistaken } from "../lib/error";
import { Expression } from "./expression";

import { Filter } from "../client/filter";
import { paged } from "../runtime/context/values";
import type { JSONValue } from "convex/values";
import { ensureReplicatedIndex } from "../schema/define";
import type { Capture } from "./capture";
import { Range } from "./range";
import { Forwarded } from "../lib/forwarded";
import type { Pass, Single } from "../../../../docs/spec/queries/pagination.yaml";
import type { Stand } from "../../../../docs/spec/sync/pages.yaml";
import type { Deployment } from "../../../../docs/spec/mutations/replay.yaml";
import type { Nested } from "../../../../docs/spec/runtime/meta.yaml";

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

/** {@link Nested} */
export function pathReference(path: string): object {
  return { [TO_REFERENCE_PATH]: path };
}

interface Source {
  index: string;
  range: Range;
  order: "asc" | "desc";
  predicates: readonly ((row: GenericDocument) => boolean)[];
  read: readonly string[];
}

type Target =
  | { kind: "initial"; inner: HostedQuery }
  | { kind: "indexed"; inner: Query<GenericTableInfo> }
  | { kind: "ordered"; inner: OrderedQuery<GenericTableInfo> };

export class ProjectedQuery implements HostedQuery {
  constructor(
    private readonly capture: Capture,
    private readonly table: string,
    private target: Target,
    private readonly source: Source = {
      index: "by_creation_time",
      range: new Range(),
      order: "asc",
      predicates: [],
      read: [],
    },
  ) {}

  fullTableScan(): Query<GenericTableInfo> {
    if (this.target.kind !== "initial") this.invalidChain("fullTableScan");
    return this.next({ kind: "indexed", inner: this.target.inner.fullTableScan() }, {});
  }

  withIndex(...args: Parameters<HostedQuery["withIndex"]>): Query<GenericTableInfo> {
    ensureReplicatedIndex(this.capture.placements, this.table, args[0]);
    if (this.target.kind !== "initial") this.invalidChain("withIndex", ...args);
    const { inner } = this.target;
    const { range: recorded, result } = Range.forwarded(args[1], (callback) =>
      inner.withIndex(args[0], callback),
    );
    const range = this.capture.reads === undefined ? this.source.range : recorded;
    return this.next({ kind: "indexed", inner: result }, { index: args[0], range });
  }

  withSearchIndex(
    ...args: Parameters<HostedQuery["withSearchIndex"]>
  ): OrderedQuery<GenericTableInfo> {
    ensureReplicatedIndex(this.capture.placements, this.table, args[0]);
    if (this.target.kind !== "initial") this.invalidChain("withSearchIndex", ...args);
    return this.next({ kind: "ordered", inner: this.target.inner.withSearchIndex(...args) }, {});
  }

  order(order: "asc" | "desc"): OrderedQuery<GenericTableInfo> {
    if (this.target.kind === "ordered") this.invalidChain("order", order);
    return this.next({ kind: "ordered", inner: this.target.inner.order(order) }, { order });
  }

  filter(predicate: Parameters<HostedQuery["filter"]>[0]): this {
    const target = this.target;
    const { value: encoded, result } = new Forwarded<JSONValue>(
      "A filter's predicate must return an expression or a value.",
    ).call(
      predicate,
      (forwarded) => {
        if (target.kind === "initial")
          return { kind: "initial" as const, inner: target.inner.filter(forwarded) };
        if (target.kind === "indexed")
          return { kind: "indexed" as const, inner: target.inner.filter(forwarded) };
        return { kind: "ordered" as const, inner: target.inner.filter(forwarded) };
      },
      Filter.decode,
    );
    this.target = result;
    const expression = Expression.decode(encoded);
    const test = (row: GenericDocument): boolean => {
      try {
        return expression.passes(row);
      } catch (error) {
        throw caught(mistaken(errorMessage(error)));
      }
    };
    this.source.predicates = [...this.source.predicates, test];
    this.source.read = [...this.source.read, ...expression.fields];
    return this;
  }

  get #met(): string[] {
    return [...this.capture.indexed(this.table, this.source.index), ...this.source.read];
  }

  /** {@link Single}, {@link Pass} */
  async paginate(asked: PaginationOptions): Promise<PaginationResult<GenericDocument>> {
    const options = paged(asked);
    const { index, range } = this.source;
    const page = await this.capture.turn.act(
      async () => await this.capture.paginated(() => this.target.inner.paginate(options)),
    );
    const fields = this.capture.reads?.fields(this.table, index, range);
    const rows = page.page.flatMap(({ _id }) => (typeof _id === "string" ? [_id] : []));
    const middle = Math.floor(rows.length / 2);
    /** {@link Stand} */
    if (fields !== undefined) {
      if (!page.isDone || (options.endCursor ?? null) !== null)
        this.capture.minted.push({ cursor: page.continueCursor, table: this.table, fields, rows });
      if (typeof page.splitCursor === "string")
        this.capture.minted.push({
          cursor: page.splitCursor,
          table: this.table,
          fields,
          rows: this.source.predicates.length === 0 ? rows.slice(0, middle + 1) : [],
        });
    }
    return { ...page, page: await this.capture.projectRows(this.table, page.page, this.#met) };
  }

  async collect(): Promise<GenericDocument[]> {
    return await this.capture.projectRows(
      this.table,
      await this.capture.turn.act(() => this.target.inner.collect()),
      this.#met,
    );
  }

  async take(n: number): Promise<GenericDocument[]> {
    return this.capture.projectRows(
      this.table,
      await this.capture.turn.act(() => this.target.inner.take(n)),
      this.#met,
    );
  }

  async first(): Promise<GenericDocument | null> {
    const first = await this.capture.turn.act(() => this.target.inner.first());
    const [row = null] = await this.capture.projectRows(
      this.table,
      first === null ? [] : [first],
      this.#met,
    );
    return this.capture.hand(this.table, row);
  }

  async unique(): Promise<GenericDocument | null> {
    const rows = await this.capture.turn.act(() => this.target.inner.take(2));
    const [first, second] = rows;
    if (first !== undefined && second !== undefined) {
      await this.capture.repeated(this.table, rows);
      const ids = [first._id, second._id].map((id) => (typeof id === "string" ? id : ""));
      throw caught(
        mistaken(
          `unique() query returned more than one result from table ${this.table}:
 [${ids.join(", ")}, ...]`,
        ),
      );
    }
    const [row = null] = await this.capture.projectRows(
      this.table,
      first === undefined ? [] : [first],
      this.#met,
      "unique",
    );
    return this.capture.hand(this.table, row);
  }

  async *[Symbol.asyncIterator](): AsyncIterator<GenericDocument> {
    const rows = this.target.inner[Symbol.asyncIterator]();
    const met = this.#met;
    let open = true;
    try {
      for (;;) {
        open = false;
        const step = await this.capture.turn.act(() => rows.next());
        if (step.done === true) return;
        open = true;
        const [projected] = await this.capture.projectRows(this.table, [step.value], met);
        if (projected !== undefined) yield this.capture.hand(this.table, projected);
      }
    } finally {
      if (open) await this.capture.turn.after(async () => await rows.return?.());
    }
  }

  private next(target: Target, source: Partial<Source>): ProjectedQuery {
    return new ProjectedQuery(this.capture, this.table, target, { ...this.source, ...source });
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
