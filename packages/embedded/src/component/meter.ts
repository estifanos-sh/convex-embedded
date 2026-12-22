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

import { inadmissible } from "../lib/error";
import { Limit, type Metric, type Usage } from "../lib/limit";
import { LIMITS } from "../lib/limits";
import { Overrun } from "./overrun";
import type { Loaded } from "./loaded";
import type {
  Born,
  Hold,
  Owed,
  Settled,
  Snapshot,
  Started as Begun,
} from "../../../../docs/spec/fields/log.yaml";
import type {
  Convex,
  Guarded,
  Line,
  Ranged,
  Replay,
  Settle,
  System,
  Text,
  Worded,
} from "../../../../docs/spec/runtime/limits/transactions.yaml";
import type { Load, Nested, Uncharged } from "../../../../docs/spec/runtime/meta.yaml";
import type { Unreturned } from "../../../../docs/spec/sync/pages.yaml";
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

/** {@link System} */
export interface Opened {
  count: number;
  state: { kind: "open" } | { kind: "failed"; error: Error };
  /** {@link Guarded} */
  covered?: Set<string>;
}

/** {@link Line} */
export const WARNING = 0.8;

/** {@link Replay}: what a push's admit depends on, as its device holds it. */
export interface Admit {
  /** It names the deployment's epoch, so it stamps none. */
  readonly epoch: boolean;
  /** Its replica holds an answer, so its admission files no ancestry. */
  readonly answered: boolean;
}

/** {@link Convex}, {@link Text} */
export class Meter {
  static readonly UNREAD: Read = { databaseQueries: 0, documentsRead: 0, bytesRead: 0 };

  /** {@link Replay}: what a push spends past its record's run, the device's meter's prediction of
   * it (crates/kernel/src/handlers/meter.rs, `replays`), which the deployment holds a run to before
   * the crossing after it. `minted` holds each distinct minted id its arguments name, by table. */
  static replays(
    this: void,
    held: Admit,
    contexts: { readonly context: number; readonly fields: number; readonly push: number },
    minted: readonly string[],
  ): Partial<Usage> {
    const stamped = held.epoch ? 0 : 1;
    const ancestry = held.answered ? 0 : 1;
    const settles = 3 * ancestry + 2;
    const looked =
      minted.length === 0 ? 0 : contexts.fields === 0 ? LIMITS.loadIndexRanges : contexts.fields;
    let mintedBytes = 0;
    for (const table of minted) mintedBytes += LIMITS.componentRowBytes + 2 * table.length;
    return Meter.plus(
      {
        documentsRead:
          LIMITS.replayDocumentsRead + settles * LIMITS.settleDocumentsRead + minted.length,
        bytesRead: LIMITS.replayBytesRead + settles * LIMITS.settleBytesRead + mintedBytes,
        databaseQueries:
          contexts.push +
          LIMITS.loadIndexRanges +
          Math.max(Meter.#admit(held), Meter.#reserved(contexts.fields)) +
          contexts.context +
          settles * LIMITS.settleIndexRanges +
          looked +
          minted.length,
        documentsWritten:
          stamped * LIMITS.stampDocumentsWritten + LIMITS.replayDocumentsWritten + ancestry,
        bytesWritten: stamped * LIMITS.stampBytesWritten + LIMITS.replayBytesWritten,
        functionsScheduled: 1,
        scheduledFunctionArgsBytes: LIMITS.stepArgumentBytes,
      },
      Meter.file(held, contexts.fields),
    );
  }

  /** {@link Replay}: the crossing a push makes outside its record's nested call to file what that
   * call judged (docs/spec/fields/log.yaml, Hold): the `fields` module's load, the admission it
   * reads (its stamp, the replica's admission row and bind, the receipt) and its settle, past one
   * read the nested call's transaction counted past its cap. */
  static file(this: void, held: Admit, fields: number): Partial<Usage> {
    return {
      documentsRead: LIMITS.replayDocumentsRead + LIMITS.settleDocumentsRead + 1,
      bytesRead: LIMITS.replayBytesRead + LIMITS.settleBytesRead + LIMITS.documentBytes,
      databaseQueries: Meter.#reserved(fields) + Meter.#admit(held) + LIMITS.settleIndexRanges + 1,
    };
  }

  /** {@link Replay}: a push's admit, its stamp where it names no epoch. */
  static #admit(this: void, held: Admit): number {
    return LIMITS.startIndexRanges + (held.epoch ? 0 : LIMITS.stampIndexRanges);
  }

  /** {@link Guarded}: a call's load, its module's counted context or a call's where none. */
  static #reserved(this: void, context: number): number {
    return context === 0 ? LIMITS.callIndexRanges : context;
  }

  /** {@link Settle} */
  static readonly FOLD: Partial<Usage> = {
    documentsRead: 256,
    bytesRead: 4 * LIMITS.documentBytes,
    databaseQueries: 128,
  };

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

  /** {@link Guarded}, {@link Load} */
  static readonly CALL: Partial<Usage> = { databaseQueries: LIMITS.callIndexRanges };
  /** {@link Nested} */
  static readonly LOAD: Partial<Usage> = { databaseQueries: LIMITS.loadIndexRanges };
  /** {@link Unreturned} */
  static ask(this: void, row: number): Partial<Usage> {
    return Meter.plus(Meter.swept(row), { databaseQueries: 1 });
  }

  /** {@link Unreturned} */
  static swept(this: void, row: number): Partial<Usage> {
    return {
      databaseQueries: 1,
      documentsRead: 2,
      bytesRead: 2 * row,
      documentsWritten: 1,
      bytesWritten: row,
    };
  }

  /** {@link Unreturned} */
  static sweep(this: void, row: number): Partial<Usage> {
    return { databaseQueries: 2, documentsRead: 1, bytesRead: row };
  }

  /** {@link Owed} */
  static readonly OWED: Partial<Usage> = {
    databaseQueries: 6,
    documentsRead: 6,
    bytesRead: 2 * LIMITS.documentBytes + 4 * LIMITS.componentRowBytes,
  };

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

  /** {@link Uncharged} */
  static readonly #CARRIED: ReadonlySet<Metric> = new Set<Metric>([
    "functionsScheduled",
    "scheduledFunctionArgsBytes",
    "filesRead",
    "fileReadBytes",
  ]);

  /** {@link Line} */
  constructor(
    private readonly ctx: { meta: QueryMeta },
    private readonly held: Partial<Usage> = {},
  ) {}

  /** {@link Guarded} */
  #admitted: Partial<Usage> = {};

  /** {@link Guarded} */
  readonly #dispatched: Partial<Usage>[] = [{}];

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

  /** {@link Uncharged} */
  static uncharged(this: void, metrics: TransactionMetrics): TransactionMetrics {
    const out = { ...metrics };
    for (const metric of Limit.METRICS) {
      if (Meter.#CARRIED.has(metric)) continue;
      const { used, remaining } = metrics[metric];
      out[metric] = { used: 0, remaining: used + remaining };
    }
    return out;
  }

  /** {@link Nested} */
  static handed(
    this: void,
    metrics: TransactionMetrics,
    budget: TransactionLimits,
    from?: Usage,
  ): TransactionMetrics {
    const out = { ...metrics };
    for (const metric of Limit.METRICS) {
      const amount = budget[metric];
      if (amount === undefined) continue;
      const { used, remaining } = metrics[metric];
      const spent = from === undefined ? 0 : used - from[metric];
      out[metric] = { used, remaining: Math.min(remaining, amount - spent) };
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
    loaded: Loaded,
    opened?: Opened,
    settles?: readonly unknown[],
  ): Ctx;
  static guard(
    this: void,
    ctx: Reader,
    loaded: Loaded,
    opened?: Opened,
    settles?: readonly unknown[],
  ): Reader;
  static guard(
    this: void,
    ctx: Ctx | Reader,
    loaded: Loaded,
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
      const held =
        Reflect.get(Object(args[1]), "useStaleSnapshot") === true
          ? undefined
          : await meter.#call(loaded, covered, free, query);
      return await meter.#dispatch(held, opened, async () => await ctx.runQuery(query, ...args));
    };
    if (!("runMutation" in ctx)) return loaded.on({ ...ctx, runQuery });
    const runMutation = async <
      Mutation extends
        | FunctionReference<"mutation", "public" | "internal">
        | FunctionReference_future<"mutation", "public" | "internal">,
    >(
      mutation: Mutation,
      ...args: ArgsAndOptions<Mutation, { transactionLimits?: TransactionLimits }>
    ): Promise<FunctionReturnType<Mutation>> => {
      const held = await meter.#call(loaded, covered, free, mutation);
      return await meter.#dispatch(
        held,
        opened,
        async () => await ctx.runMutation(mutation, ...args),
      );
    };
    return loaded.on({ ...ctx, runQuery, runMutation });
  }

  /** {@link System} */
  static #open(this: void, opened: Opened | undefined): void {
    if (opened !== undefined) opened.count += 1;
  }

  /** {@link Guarded} */
  async #call(
    loaded: Loaded,
    covered: Set<string>,
    free: ReadonlySet<string>,
    called: unknown,
  ): Promise<Partial<Usage> | undefined> {
    const checked = !covered.delete(Meter.module(called)) && !free.has(Meter.#path(called));
    const shown = this.#dispatched.length - 1;
    const metrics = checked ? await this.ctx.meta.getTransactionMetrics() : undefined;
    let held: Partial<Usage> | undefined;
    await loaded.admit(called, (reserve) => {
      if (metrics === undefined) return;
      const unshown = Meter.plus(this.#admitted, Meter.#negated(this.#dispatched[shown] ?? {}));
      Meter.held(Meter.less(metrics, unshown), reserve);
      held = reserve;
      this.#admitted = Meter.plus(this.#admitted, reserve);
    });
    return held;
  }

  /** {@link Guarded} */
  async #dispatch<T>(
    held: Partial<Usage> | undefined,
    opened: Opened | undefined,
    call: () => Promise<T>,
  ): Promise<T> {
    Meter.#open(opened);
    const answer = call();
    if (held !== undefined) this.#dispatched.push(Meter.plus(this.#dispatched.at(-1) ?? {}, held));
    return await answer;
  }

  static #negated(this: void, usage: Partial<Usage>): Partial<Usage> {
    return Object.fromEntries(Limit.METRICS.map((metric) => [metric, -(usage[metric] ?? 0)]));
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
    throw inadmissible("limitExceeded", message);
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
    return await new Overrun(this.ctx).refuse(error);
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
