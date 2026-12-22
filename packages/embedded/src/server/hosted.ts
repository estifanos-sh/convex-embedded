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

import { Filter } from "../client/filter";
import type { JSONValue } from "convex/values";
import { ensureReplicatedIndex } from "../schema/define";
import type { Capture } from "./capture";
import { Range } from "./range";
import { Searched } from "./searched";
import { Forwarded } from "../lib/forwarded";
import type { Grown, Pass, Single } from "../../../../docs/spec/queries/pagination.yaml";
import type { Stand } from "../../../../docs/spec/sync/pages.yaml";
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
  /** {@link Grown} */
  spelled: readonly JSONValue[];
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
      spelled: [],
    },
  ) {}

  fullTableScan(): Query<GenericTableInfo> {
    if (this.target.kind !== "initial") this.invalidChain("fullTableScan");
    return this.next(
      { kind: "indexed", inner: this.target.inner.fullTableScan() },
      { spelled: this.#spell(["fullTableScan"]) },
    );
  }

  withIndex(...args: Parameters<HostedQuery["withIndex"]>): Query<GenericTableInfo> {
    ensureReplicatedIndex(this.capture.placements, this.table, args[0]);
    if (this.target.kind !== "initial") this.invalidChain("withIndex", ...args);
    const { inner } = this.target;
    const { range: recorded, result } = Range.forwarded(args[1], (callback) =>
      inner.withIndex(args[0], callback),
    );
    const range = this.capture.reads === undefined ? this.source.range : recorded;
    return this.next(
      { kind: "indexed", inner: result },
      { index: args[0], range, spelled: this.#spell(["withIndex", args[0], recorded.spelled]) },
    );
  }

  withSearchIndex(
    ...args: Parameters<HostedQuery["withSearchIndex"]>
  ): OrderedQuery<GenericTableInfo> {
    ensureReplicatedIndex(this.capture.placements, this.table, args[0]);
    if (this.target.kind !== "initial") this.invalidChain("withSearchIndex", ...args);
    const [index, search] = args;
    const initial = this.target.inner;
    const searched = new Forwarded<JSONValue>(
      "A search filter",
      "Search filter callback must return its search filter builder.",
    ).call(search, (built) => initial.withSearchIndex(index, built), Searched.decode);
    return this.next(
      { kind: "ordered", inner: searched.result },
      { spelled: this.#spell(["withSearchIndex", index, searched.value]) },
    );
  }

  order(order: "asc" | "desc"): OrderedQuery<GenericTableInfo> {
    if (this.target.kind === "ordered") this.invalidChain("order", order);
    return this.next(
      { kind: "ordered", inner: this.target.inner.order(order) },
      { order, spelled: this.#spell(["order", order]) },
    );
  }

  filter(predicate: Parameters<HostedQuery["filter"]>[0]): this {
    const target = this.target;
    const { value: encoded, result } = new Forwarded<JSONValue>(
      "A filter's predicate",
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
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", errorMessage(error));
      }
    };
    this.source.predicates = [...this.source.predicates, test];
    this.source.read = [...this.source.read, ...expression.fields];
    this.source.spelled = this.#spell(["filter", encoded]);
    return this;
  }

  /** {@link Grown} */
  #spell(step: JSONValue): readonly JSONValue[] {
    return [...this.source.spelled, step];
  }

  get #met(): string[] {
    return [...this.capture.indexed(this.table, this.source.index), ...this.source.read];
  }

  /** {@link Single}, {@link Pass} */
  async paginate(options: PaginationOptions): Promise<PaginationResult<GenericDocument>> {
    const { index, range } = this.source;
    const page = await this.capture.turn.after(
      async () =>
        await this.capture.paginated(
          JSON.stringify([this.table, this.source.spelled, options.cursor ?? null]),
          () => this.target.inner.paginate(options),
        ),
    );
    const fields = this.capture.reads?.fields(this.table, index, range);
    /** {@link Stand} */
    if (fields !== undefined && (!page.isDone || (options.endCursor ?? null) !== null))
      this.capture.minted.push({
        cursor: page.continueCursor,
        table: this.table,
        fields,
        rows: page.page.flatMap(({ _id }) => (typeof _id === "string" ? [_id] : [])),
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
