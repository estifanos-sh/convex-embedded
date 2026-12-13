import { ConvexError, type Infer, v } from "convex/values";
import { getFunctionAddress } from "convex/server";
import type {
  AdvancedRunQueryOptions,
  ArgsAndOptions,
  FunctionReference,
  FunctionReference_future,
  FunctionReturnType,
  GenericDataModel,
  GenericMutationCtx,
  GenericQueryCtx,
  QueryMeta,
  TransactionLimits,
  TransactionMetrics,
} from "convex/server";

import { Limit, type Metric, type Usage } from "../lib/limit";
import { LIMITS } from "../lib/limits";
import type { Loads } from "./loads";
import type { Span } from "./sequenced/lineage";
import type {
  Born,
  Collected,
  Fence,
  Hold,
  Owed,
  Settled,
  Snapshot,
  Started as Begun,
} from "../../../../docs/spec/fields/log.yaml";
import type {
  Component,
  Convex,
  Guarded,
  Line,
  Ranged,
  Replay,
  Room,
  Settle,
  Started,
  System,
  Text,
  Worded,
} from "../../../../docs/spec/runtime/limits/transactions.yaml";
import type { Nested, Uncharged } from "../../../../docs/spec/runtime/meta.yaml";
import type { Versioned } from "../../../../docs/spec/fields/merge.yaml";

type Ctx = GenericMutationCtx<GenericDataModel>;
type Reader = GenericQueryCtx<GenericDataModel>;

/** {@link Snapshot} */
export const readValidator = () =>
  v.object({
    databaseQueries: v.number(),
    documentsRead: v.number(),
    bytesRead: v.number(),
  });
export type Read = Infer<ReturnType<typeof readValidator>>;

export interface Counted {
  readonly fields: number;
  readonly rows: number;
}

/** {@link Counted}, {@link Versioned}, {@link Begun} */
export interface Bodied extends Counted {
  /** {@link Replay} */
  readonly bytes: number;
  readonly started: Counted;
}

/** {@link System}, {@link Room} */
export interface Opened {
  count: number;
  /** {@link Room} */
  room?: number;
  /** {@link Room} */
  state: { kind: "open" } | { kind: "failed"; error: Error };
  /** {@link Guarded} */
  covered?: Set<string>;
}

/** {@link Line} */
export const WARNING = 0.8;

/** {@link Worded} */
const NESTED = /in a single function execution \(limit: \d+(\.\d)?( bytes| [KMG]i?B)?\)/;

/** {@link Worded} */
const SIZED = /(Arguments for .+ are|return value is) too large \(actual: /;

/** {@link Convex}, {@link Text} */
export class Meter {
  static readonly UNREAD: Read = { databaseQueries: 0, documentsRead: 0, bytesRead: 0 };

  /** {@link Settle}, {@link Replay}, {@link Guarded}, {@link Component} */
  static readonly SETTLE: Partial<Usage> = {
    documentsRead: LIMITS.settleDocumentsRead,
    bytesRead: LIMITS.settleBytesRead,
    databaseQueries: LIMITS.settleIndexRanges,
  };

  /** {@link Settle} */
  static readonly FOLD: Partial<Usage> = {
    documentsRead: 256,
    bytesRead: 4 * LIMITS.documentBytes,
    databaseQueries: 128,
  };

  /** {@link Replay}, {@link Collected} */
  static gone(this: void, named: boolean): Partial<Usage> {
    return named ? { databaseQueries: LIMITS.staleIndexRanges } : {};
  }

  /** {@link Line} */
  static readonly LINE: Partial<Usage> = Object.fromEntries(
    Limit.METRICS.map((metric): [Metric, number] => [
      metric,
      Limit.OF[metric] - Math.floor(WARNING * Limit.OF[metric]),
    ]),
  );

  /** docs/spec/sync/reset.md, Cost */
  static readonly STEP: Partial<Usage> = {
    databaseQueries: 64,
    documentsRead: 256,
    documentsWritten: 256,
    bytesRead: 4 * LIMITS.documentBytes,
    bytesWritten: 4 * LIMITS.documentBytes,
  };

  /** {@link Guarded} */
  static readonly CALL: Partial<Usage> = { databaseQueries: LIMITS.callIndexRanges };

  /** {@link Replay} */
  static admits(this: void, stamping: boolean): Partial<Usage> {
    return {
      documentsRead: LIMITS.replayDocumentsRead + LIMITS.settleDocumentsRead,
      bytesRead: LIMITS.replayBytesRead + LIMITS.settleBytesRead,
      databaseQueries: LIMITS.startIndexRanges + (stamping ? LIMITS.stampIndexRanges : 0),
      ...(stamping
        ? {
            documentsWritten: LIMITS.stampDocumentsWritten,
            bytesWritten: LIMITS.stampBytesWritten,
          }
        : {}),
    };
  }

  /** {@link Replay}, {@link Guarded} */
  static log(
    this: void,
    load: Partial<Usage>,
    admits: Partial<Usage>,
    records: number,
  ): Partial<Usage> {
    return Meter.plus(Meter.max(load, admits), Meter.times(Meter.SETTLE, records));
  }

  /** {@link Owed} */
  static readonly OWED: Partial<Usage> = {
    databaseQueries: 6,
    documentsRead: 6,
    bytesRead: 2 * LIMITS.documentBytes + 4 * LIMITS.componentRowBytes,
  };

  /** {@link Replay}, {@link Fence} */
  static readonly FENCE: Partial<Usage> = {
    documentsWritten: 1,
    bytesWritten: 2 * LIMITS.componentRowBytes,
  };

  /** {@link Replay}, {@link Collected} */
  static readonly FENCES: Partial<Usage> = {
    documentsWritten: 1,
    bytesWritten: LIMITS.componentRowBytes,
    functionsScheduled: 1,
    scheduledFunctionArgsBytes: LIMITS.stepArgumentBytes,
  };

  /** {@link Fence} */
  static readonly UNFENCED: Partial<Usage> = {
    databaseQueries: 1,
    documentsRead: 1,
    bytesRead: LIMITS.componentRowBytes,
  };

  /** {@link Replay} */
  static fences(this: void, rows: number): Partial<Usage> {
    return Meter.plus(
      Meter.times(Meter.FENCE, rows),
      Meter.times(Meter.FENCES, Math.ceil(rows / LIMITS.arrayItems)),
    );
  }

  /** {@link Started} */
  static record(this: void, spans: readonly Span[]): Partial<Usage> {
    if (spans.length === 0) return { databaseQueries: LIMITS.callIndexRanges };
    let pages = 0;
    let bytes = 0;
    for (const { table, first, last } of spans) {
      pages += last - first + 1;
      bytes += (last - first + 1) * (LIMITS.mintBytes + 2 * table.length);
    }
    return {
      databaseQueries: 2 * LIMITS.callIndexRanges + spans.length,
      documentsRead: pages,
      bytesRead: bytes,
    };
  }

  /** {@link Born} */
  static born(this: void, rows: number, containers: number, bytes: number): Partial<Usage> {
    return {
      databaseQueries:
        rows === 0
          ? 0
          : LIMITS.foldIndexRanges +
            rows * LIMITS.bornIndexRanges +
            containers * LIMITS.bornContainerIndexRanges,
      documentsRead: rows * LIMITS.fieldDocumentsRead,
      bytesRead: bytes + rows * LIMITS.fieldBytesRead,
      documentsWritten: rows * LIMITS.fieldDocumentsWritten,
      bytesWritten: 2 * bytes + rows * LIMITS.fieldBytesWritten,
    };
  }

  /** {@link Replay}, {@link Begun} */
  static readonly START = 2;

  /** {@link Replay}, {@link Hold}, {@link Uncharged} */
  static readonly ADMITTED = 1;

  /** {@link Replay}, {@link Hold} */
  static readonly CONTROL = 1;

  /** {@link Replay} */
  static written(this: void, read: { readonly started: Counted }): Partial<Usage> {
    return read.started.rows === 0
      ? {}
      : { databaseQueries: read.started.rows * LIMITS.heldRowIndexRanges };
  }

  /** {@link Replay}, {@link ADMITTED}, {@link CONTROL}, {@link Born} */
  static chunks(this: void, read: Bodied, born: Counted, once: boolean): Partial<Usage> {
    const fields = read.fields + born.fields;
    if (fields === 0) return {};
    const first = once ? 1 : 0;
    return {
      databaseQueries:
        first * Meter.ADMITTED +
        read.started.fields * Meter.CONTROL +
        read.started.rows * LIMITS.heldRowIndexRanges,
      documentsRead: first + read.started.fields + read.started.rows + born.rows,
      bytesRead:
        first * LIMITS.componentRowBytes +
        read.started.fields * LIMITS.heldFieldBytesRead +
        read.bytes,
      documentsWritten:
        first * LIMITS.heldDocumentsWritten +
        read.fields * LIMITS.heldFieldDocumentsWritten -
        read.started.fields * Meter.START,
      bytesWritten: first * LIMITS.heldBytesWritten + read.fields * LIMITS.heldFieldBytesWritten,
      functionsScheduled: first,
      scheduledFunctionArgsBytes: read.fields * LIMITS.stepArgumentBytes,
    };
  }

  /** {@link Line} */
  constructor(
    private readonly ctx: { meta: QueryMeta },
    private readonly held: Partial<Usage> = {},
  ) {}

  /** {@link Guarded} */
  async residual(reserve: Partial<Usage> = {}): Promise<Usage> {
    return this.#hand(await this.ctx.meta.getTransactionMetrics(), reserve);
  }

  #hand(metrics: TransactionMetrics, reserve: Partial<Usage>): Usage {
    const left = Meter.#left(metrics, reserve);
    for (const metric of Limit.METRICS) left[metric] = Math.max(0, left[metric]);
    return left;
  }

  /** {@link Guarded} */
  async within(need: Partial<Usage>, reserve: Partial<Usage>): Promise<Usage | string> {
    const metrics = await this.ctx.meta.getTransactionMetrics();
    return Meter.short(metrics, need) ?? this.#hand(metrics, reserve);
  }

  async used(): Promise<Usage> {
    return Meter.usage(await this.metrics());
  }

  async metrics(): Promise<TransactionMetrics> {
    return await this.ctx.meta.getTransactionMetrics();
  }

  static usage(this: void, metrics: TransactionMetrics): Usage {
    const used = { ...Limit.OF };
    for (const metric of Limit.METRICS) used[metric] = metrics[metric].used;
    return used;
  }

  static most(this: void, a: Partial<Usage>, before: Usage, after: Usage): Partial<Usage> {
    const most = { ...a };
    for (const metric of Limit.METRICS)
      most[metric] = Math.max(a[metric] ?? 0, after[metric] - before[metric]);
    return most;
  }

  static times(this: void, a: Partial<Usage>, n: number): Partial<Usage> {
    const sum = { ...a };
    for (const metric of Limit.METRICS) sum[metric] = (a[metric] ?? 0) * n;
    return sum;
  }

  static max(this: void, a: Partial<Usage>, b: Partial<Usage>): Partial<Usage> {
    const most = { ...a };
    for (const metric of Limit.METRICS) most[metric] = Math.max(a[metric] ?? 0, b[metric] ?? 0);
    return most;
  }

  /** {@link Snapshot} */
  static async read(this: void, meta: QueryMeta): Promise<Read> {
    const { databaseQueries, documentsRead, bytesRead } = await meta.getTransactionMetrics();
    return {
      databaseQueries: databaseQueries.used,
      documentsRead: documentsRead.used,
      bytesRead: bytesRead.used,
    };
  }

  static more(this: void, a: Read, b: Read): Read {
    return {
      databaseQueries: a.databaseQueries + b.databaseQueries,
      documentsRead: a.documentsRead + b.documentsRead,
      bytesRead: a.bytesRead + b.bytesRead,
    };
  }

  static less(
    this: void,
    metrics: TransactionMetrics,
    reserve: Partial<Usage>,
  ): TransactionMetrics {
    const out = { ...metrics };
    for (const metric of Limit.METRICS) {
      const { used, remaining } = metrics[metric];
      out[metric] = { used, remaining: Math.max(0, remaining - (reserve[metric] ?? 0)) };
    }
    return out;
  }

  /** {@link Snapshot} */
  static spent(this: void, metrics: TransactionMetrics, read: Read): TransactionMetrics {
    const spend = (metric: keyof Read) => ({
      used: metrics[metric].used + read[metric],
      remaining: Math.max(0, metrics[metric].remaining - read[metric]),
    });
    return {
      ...metrics,
      databaseQueries: spend("databaseQueries"),
      documentsRead: spend("documentsRead"),
      bytesRead: spend("bytesRead"),
    };
  }

  /** {@link Nested} */
  static handed(
    this: void,
    metrics: TransactionMetrics,
    budget: TransactionLimits,
  ): TransactionMetrics {
    const out = { ...metrics };
    for (const metric of Limit.METRICS) {
      const amount = budget[metric];
      if (amount === undefined) continue;
      const { used, remaining } = metrics[metric];
      out[metric] = { used, remaining: Math.min(remaining, amount) };
    }
    return out;
  }

  /** {@link Nested} */
  static budgeted(
    this: void,
    standing: Read,
    metrics: TransactionMetrics,
    budget: TransactionLimits,
  ): Read {
    const left = (metric: keyof Read) => {
      const amount = budget[metric];
      if (amount === undefined) return standing[metric];
      return Math.max(0, standing[metric] - Math.max(0, metrics[metric].remaining - amount));
    };
    return {
      databaseQueries: left("databaseQueries"),
      documentsRead: left("documentsRead"),
      bytesRead: left("bytesRead"),
    };
  }

  /** {@link Hold} */
  static validator(this: void) {
    return v.object({
      documentsRead: v.number(),
      bytesRead: v.number(),
      databaseQueries: v.number(),
      documentsWritten: v.number(),
      bytesWritten: v.number(),
      functionsScheduled: v.number(),
      scheduledFunctionArgsBytes: v.number(),
      filesWritten: v.number(),
      fileWriteBytes: v.number(),
      filesRead: v.number(),
      fileReadBytes: v.number(),
    });
  }

  /** {@link Hold} */
  static drafted(
    this: void,
    room: Usage,
    spent: TransactionMetrics,
    written: { readonly documents: number; readonly bytes: number },
  ): TransactionMetrics {
    const metrics = { ...spent };
    for (const metric of Limit.METRICS) {
      const used =
        spent[metric].used +
        (metric === "documentsWritten" ? written.documents : 0) +
        (metric === "bytesWritten" ? written.bytes : 0);
      metrics[metric] = { used, remaining: room[metric] - used };
    }
    return metrics;
  }

  static plus(this: void, a: Partial<Usage>, b: Partial<Usage>): Partial<Usage> {
    const sum = { ...a };
    for (const metric of Limit.METRICS) sum[metric] = (a[metric] ?? 0) + (b[metric] ?? 0);
    return sum;
  }

  /** {@link Guarded}, {@link Uncharged} */
  static guard(
    this: void,
    ctx: Ctx,
    loads: Loads,
    opened?: Opened,
    settles?: readonly unknown[],
  ): Ctx;
  static guard(
    this: void,
    ctx: Reader,
    loads: Loads,
    opened?: Opened,
    settles?: readonly unknown[],
  ): Reader;
  static guard(
    this: void,
    ctx: Ctx | Reader,
    loads: Loads,
    opened?: Opened,
    settles: readonly unknown[] = [],
  ): Ctx | Reader {
    const meter = new Meter(ctx);
    const covered = opened === undefined ? new Set<string>() : (opened.covered ??= new Set());
    const free = new Set(settles.map((reference) => Meter.#path(reference)));
    const runQuery = async <
      Query extends
        | FunctionReference<"query", "public" | "internal">
        | FunctionReference_future<"query", "public" | "internal">,
    >(
      query: Query,
      ...args: ArgsAndOptions<Query, AdvancedRunQueryOptions>
    ): Promise<FunctionReturnType<Query>> => {
      if (Reflect.get(Object(args[1]), "useStaleSnapshot") !== true)
        await meter.#call(loads, covered, free, query);
      Meter.#open(opened);
      return await ctx.runQuery(query, ...args);
    };
    if (!("runMutation" in ctx)) return { ...ctx, runQuery };
    const runMutation = async <
      Mutation extends
        | FunctionReference<"mutation", "public" | "internal">
        | FunctionReference_future<"mutation", "public" | "internal">,
    >(
      mutation: Mutation,
      ...args: ArgsAndOptions<Mutation, { transactionLimits?: TransactionLimits }>
    ): Promise<FunctionReturnType<Mutation>> => {
      await meter.#call(loads, covered, free, mutation);
      Meter.#open(opened);
      return await ctx.runMutation(mutation, ...args);
    };
    return { ...ctx, runQuery, runMutation };
  }

  /** {@link Room} */
  static #open(this: void, opened: Opened | undefined): void {
    if (opened === undefined) return;
    if (opened.room !== undefined && opened.count >= opened.room) {
      const error = new ConvexError({
        code: "EMBEDDED_INADMISSIBLE",
        refusal: "limitExceeded",
        message: Limit.contexts(),
      });
      if (opened.state.kind === "open") opened.state = { kind: "failed", error };
      throw error;
    }
    opened.count += 1;
  }

  /** {@link Room} */
  static past(this: void, error: unknown): Error | undefined {
    return error instanceof ConvexError &&
      typeof error.data === "object" &&
      error.data !== null &&
      Reflect.get(error.data, "message") === Limit.contexts()
      ? error
      : undefined;
  }

  async #call(
    loads: Loads,
    covered: Set<string>,
    free: ReadonlySet<string>,
    called: unknown,
  ): Promise<void> {
    if (covered.delete(Meter.module(called)) || free.has(Meter.#path(called))) return;
    await this.hold(loads.of(called));
  }

  static #path(this: void, reference: unknown): string {
    const { name, reference: path, functionHandle } = getFunctionAddress(reference);
    return (typeof name === "string" ? name : undefined) ?? path ?? functionHandle ?? "";
  }

  /** {@link Guarded} */
  static module(this: void, reference: unknown): string {
    const address = getFunctionAddress(reference);
    const { reference: path, functionHandle } = address;
    const name: unknown = address.name;
    if (typeof name === "string") return Meter.#before(name, ":");
    if (path !== undefined) return Meter.#before(path, "/");
    return functionHandle ?? "";
  }

  static #before(this: void, text: string, separator: string): string {
    const at = text.lastIndexOf(separator);
    return at < 0 ? text : text.slice(0, at);
  }

  /** {@link Convex} */
  async hold(reserve: Partial<Usage>): Promise<void> {
    Meter.held(await this.ctx.meta.getTransactionMetrics(), reserve);
  }

  static held(this: void, metrics: TransactionMetrics, reserve: Partial<Usage>): void {
    const message = Meter.short(metrics, reserve);
    if (message === undefined) return;
    throw new ConvexError({ code: "EMBEDDED_INADMISSIBLE", refusal: "limitExceeded", message });
  }

  /** {@link Convex} */
  async shortfall(reserve: Partial<Usage>): Promise<string | undefined> {
    return Meter.short(await this.ctx.meta.getTransactionMetrics(), reserve);
  }

  static short(this: void, metrics: TransactionMetrics, reserve: Partial<Usage>) {
    const left = Meter.#left(metrics, reserve);
    const short = Limit.METRICS.find((metric) => left[metric] < 0);
    if (short === undefined) return undefined;
    const { used, remaining } = metrics[short];
    return Limit.text(short, used + remaining);
  }

  async reserve(reserve: Partial<Usage>): Promise<boolean> {
    const left = Meter.#left(await this.ctx.meta.getTransactionMetrics(), reserve);
    return Limit.METRICS.every((metric) => left[metric] >= 0);
  }

  /** {@link Ranged} */
  async room(want: number): Promise<number> {
    const left = Meter.#left(
      await this.ctx.meta.getTransactionMetrics(),
      Meter.plus(Meter.STEP, this.held),
    );
    if (left.databaseQueries < 1) return 0;
    return Math.max(
      0,
      Math.min(
        want,
        left.documentsRead,
        left.documentsWritten,
        Math.floor(left.bytesRead / LIMITS.documentBytes),
        Math.floor(left.bytesWritten / LIMITS.documentBytes),
      ),
    );
  }

  /** {@link Ranged} */
  async parts(each: Partial<Usage>): Promise<number> {
    return this.count(each, Meter.plus(Meter.STEP, this.held));
  }

  async count(each: Partial<Usage>, reserve: Partial<Usage>): Promise<number> {
    return Meter.many(await this.ctx.meta.getTransactionMetrics(), each, reserve);
  }

  static many(
    this: void,
    metrics: TransactionMetrics,
    each: Partial<Usage>,
    reserve: Partial<Usage> = {},
  ): number {
    const left = Meter.#left(metrics, reserve);
    let count = Number.POSITIVE_INFINITY;
    for (const metric of Limit.METRICS) {
      const part = each[metric] ?? 0;
      if (part > 0) count = Math.min(count, Math.floor(Math.max(0, left[metric]) / part));
    }
    return count;
  }

  async spent(): Promise<boolean> {
    return (await this.room(1)) === 0;
  }

  /** {@link Worded} */
  async refuse(
    error: unknown,
  ): Promise<ConvexError<{ code: string; refusal: string; message: string }> | undefined> {
    if (error instanceof ConvexError || !(error instanceof Error)) return undefined;
    const metrics = await this.ctx.meta.getTransactionMetrics();
    const crossed = Limit.METRICS.find((metric) => metrics[metric].remaining < 0);
    let message: string | undefined;
    if (crossed !== undefined) {
      const { used, remaining } = metrics[crossed];
      message = Limit.text(crossed, used + remaining);
    } else if (
      error.message.includes("This is a Convex limit") ||
      error.message.includes("ran out of memory") ||
      NESTED.test(error.message) ||
      SIZED.test(error.message)
    ) {
      // {@link Worded}
      const named = Limit.named(error.message);
      message =
        named === undefined
          ? `The transaction would exceed a Convex limit: https://docs.convex.dev/production/state/limits`
          : Limit.text(named);
    }
    return message === undefined
      ? undefined
      : new ConvexError({ code: "EMBEDDED_INADMISSIBLE", refusal: "limitExceeded", message });
  }

  /** {@link Settled}, {@link System} */
  static timed(this: void, error: unknown): boolean {
    return (
      error instanceof Error &&
      !(error instanceof ConvexError) &&
      error.message.startsWith("Function execution timed out")
    );
  }

  static #left(metrics: TransactionMetrics, reserve: Partial<Usage>): Record<Metric, number> {
    const left = { ...Limit.OF };
    for (const metric of Limit.METRICS)
      left[metric] = metrics[metric].remaining - (reserve[metric] ?? 0);
    return left;
  }
}
