import { ConvexError, type Infer, v } from "convex/values";
import { getFunctionName } from "convex/server";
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
import type {
  Born,
  Collected,
  Owed,
  Settled,
  Snapshot,
} from "../../../../docs/spec/fields/log.yaml";
import type {
  Guarded,
  Replay,
  Room,
  Started,
  System,
} from "../../../../docs/spec/runtime/limits/transactions.yaml";

type Ctx = GenericMutationCtx<GenericDataModel>;
type Reader = GenericQueryCtx<GenericDataModel>;

/** {@link Snapshot} */
export const readValidator = v.object({
  databaseQueries: v.number(),
  documentsRead: v.number(),
  bytesRead: v.number(),
});
export type Read = Infer<typeof readValidator>;

/** {@link System}, {@link Room} */
export interface Opened {
  count: number;
  /** The contexts the push handed a record's replay, its transport among them; none for a call's first record. */
  room?: number;
  past?: Error;
}

/**
 * Convex's `FUNCTION_LIMIT_WARNING_RATIO` (convex-backend `crates/common/src/knobs.rs`, 0.8 at
 * `1fe3f41997fe0174e78bc6e9faf24854c08d942b`): past it of any limit, Convex writes a warning to the
 * developer's function log (`crates/udf/src/warnings.rs` `approaching_limit_warning`).
 */
export const WARNING = 0.8;

/**
 * How convex-backend words a nested run past the `transactionLimits` its caller set, which carries
 * no "This is a Convex limit": "Too many documents read in a single function
 * execution (limit: 48)", and of bytes "(limit: 9227468 bytes)".
 */
const NESTED = /in a single function execution \(limit: \d+( bytes)?\)/;

/** How convex-backend words a nested call's arguments or return past 16 MiB ({@link Limit.arguments}). */
const SIZED = /(Arguments for .+ are|return value is) too large \(actual: /;

/**
 * What one transaction may still spend, as Convex itself counts it
 * (`ctx.meta.getTransactionMetrics`, convex-js `src/server/meta.ts`, 1.46.0;
 * https://docs.convex.dev/production/state/limits): the deployment's side of the device's
 * `Meter` (`crates/kernel/src/handlers/meter.rs`), over the same limits and refusal text ({@link Limit}).
 * Convex spends a transaction's metrics itself, so this meter only reads what is left and holds
 * back a reserve for the work after a step.
 */
export class Meter {
  static readonly UNREAD: Read = { databaseQueries: 0, documentsRead: 0, bytesRead: 0 };

  /**
   * {@link Replay}: what a push reads after a replay to settle a later record refused, its
   * component's call once the call's first settle loaded the component and read the replica's
   * admission: the rows it reads. A refused replay's writes roll back and its reads stay counted,
   * so only reads are reserved. The call's load it starts with free ({@link Guarded}) is held by
   * what the record holds back besides: {@link first} for a call's first record, and below the
   * warning line ({@link LINE}) for a later one.
   */
  static readonly SETTLE: Partial<Usage> = {
    documentsRead: LIMITS.settleDocumentsRead,
    bytesRead: LIMITS.settleBytesRead,
    databaseQueries: LIMITS.settleIndexRanges,
  };

  /**
   * {@link SETTLE} for a call's first record, whose settle may be the call's first component call
   * and so pays, within the load held free as it starts, the component's load and the replica's
   * admission (`startIndexRanges`), and, for a push that names no epoch, the deployment's first,
   * its stamp (`stampIndexRanges`).
   */
  static first(this: void, stamped: boolean): Partial<Usage> {
    return {
      ...Meter.SETTLE,
      databaseQueries: Math.max(
        LIMITS.callIndexRanges,
        LIMITS.startIndexRanges +
          (stamped ? LIMITS.stampIndexRanges : 0) +
          LIMITS.settleIndexRanges,
      ),
    };
  }

  /**
   * What a settle holds back of a fold or a flip, and the bytes a failed call reads past its
   * ceiling, for Convex checks them between a read's batches of documents as large as a document
   * may be.
   */
  static readonly FOLD: Partial<Usage> = {
    documentsRead: 256,
    bytesRead: 4 * LIMITS.documentBytes,
    databaseQueries: 128,
  };

  /**
   * {@link Replay}: what settling a refused record reads besides {@link SETTLE} for the rows its
   * fields name, whether each stands ({@link Collected}): one stale read of them all, and each of
   * the `rows` the record did not insert read again where it is behind, as large as a document may
   * be; a row the record inserted is gone with its refused run and reads nothing.
   */
  static gone(this: void, named: boolean, rows: number): Partial<Usage> {
    if (!named) return {};
    return {
      databaseQueries: LIMITS.staleIndexRanges + rows,
      documentsRead: rows,
      bytesRead: rows * LIMITS.documentBytes,
    };
  }

  /**
   * Of each limit, what lies past the line at which Convex warns of a transaction near it: what a
   * transaction holds back once one step of work it may split ran, so no later step takes it past
   * the line by chance and only a step that alone needs more, as its own Convex run would, does.
   */
  static readonly LINE: Partial<Usage> = Object.fromEntries(
    Limit.METRICS.map((metric): [Metric, number] => [
      metric,
      Limit.OF[metric] - Math.floor(WARNING * Limit.OF[metric]),
    ]),
  );

  /**
   * What a component step keeps back for the step it admits and the writes and schedules after
   * it: a few whole documents read and written, and the ranges and documents they cost.
   */
  static readonly STEP: Partial<Usage> = {
    databaseQueries: 64,
    documentsRead: 256,
    documentsWritten: 256,
    bytesRead: 4 * LIMITS.documentBytes,
    bytesWritten: 4 * LIMITS.documentBytes,
  };

  /**
   * What a nested call reads before its handler runs: its function's module, its component and
   * the modules it imports, which Convex merges into the transaction at its first call and reads
   * again for none after (`callIndexRanges`, measured on a cloud deployment), held back past each.
   * A nested call that crosses a limit there fails the whole transaction, uncatchably
   * (convex-backend `isolate/src/environment/udf/async_syscall.rs` `run_udf` upgrades its error to
   * a system error), so none starts without it ({@link guard}).
   */
  static readonly CALL: Partial<Usage> = { databaseQueries: LIMITS.callIndexRanges };

  /**
   * {@link Owed}: what `embedded:pull` `owed` reads of one named row at most: its log row and a
   * flagged row, each as large as a document may be, the field's live and shown marks, its
   * field's control and its replica's admission row.
   */
  static readonly OWED: Partial<Usage> = {
    databaseQueries: 6,
    documentsRead: 6,
    bytesRead: 2 * LIMITS.documentBytes + 4 * LIMITS.componentRowBytes,
  };

  /** {@link Started}, of a record whose lookup names `looked` minted ids. */
  static record(this: void, looked: number): Partial<Usage> {
    if (looked === 0) return { databaseQueries: LIMITS.callIndexRanges };
    return {
      databaseQueries: 2 * LIMITS.callIndexRanges + looked,
      documentsRead: 3 * looked,
      bytesRead: 3 * looked * LIMITS.mintBytes,
    };
  }

  /** {@link Born}: what a push holds back to fold `rows` rows of `bytes` bytes, their kinds declaring `containers` lists and trees. */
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

  /** `held`: what {@link room} keeps back past {@link STEP}, {@link LINE} for a later step. */
  constructor(
    private readonly ctx: { meta: QueryMeta },
    private readonly held: Partial<Usage> = {},
  ) {}

  /**
   * What the transaction may still spend of each metric less `reserve`, never below none: the
   * limits a nested call runs under.
   */
  async residual(reserve: Partial<Usage> = {}): Promise<Usage> {
    return this.#hand(await this.ctx.meta.getTransactionMetrics(), reserve);
  }

  #hand(metrics: TransactionMetrics, reserve: Partial<Usage>): Usage {
    const left = Meter.#left(metrics, reserve);
    for (const metric of Limit.METRICS) left[metric] = Math.max(0, left[metric]);
    return left;
  }

  /**
   * {@link residual} of `reserve` while the transaction holds `need` back, else Convex's text for
   * the limit spending `need` would cross: one read of the metrics for both.
   */
  async within(need: Partial<Usage>, reserve: Partial<Usage>): Promise<Usage | string> {
    const metrics = await this.ctx.meta.getTransactionMetrics();
    return Meter.short(metrics, need) ?? this.#hand(metrics, reserve);
  }

  /** What the transaction has spent of each metric. */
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

  /** Per metric, the larger of `a` and what `after` spent past `before`. */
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

  /** Per metric, the larger of `a` and `b`. */
  static max(this: void, a: Partial<Usage>, b: Partial<Usage>): Partial<Usage> {
    const most = { ...a };
    for (const metric of Limit.METRICS) most[metric] = Math.max(a[metric] ?? 0, b[metric] ?? 0);
    return most;
  }

  /** {@link Snapshot}: what this query read, its transaction a stale snapshot's own. */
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

  /** Per metric, `a` and `b` together. */
  static plus(this: void, a: Partial<Usage>, b: Partial<Usage>): Partial<Usage> {
    const sum = { ...a };
    for (const metric of Limit.METRICS) sum[metric] = (a[metric] ?? 0) + (b[metric] ?? 0);
    return sum;
  }

  /**
   * `ctx` whose first nested call of each function starts only while the transaction holds
   * {@link CALL} back, and is refused `limitExceeded` otherwise, typed and catchable, naming the
   * limit it would cross; a later call of a function `ctx` called loads nothing and starts free.
   */
  static guard(this: void, ctx: Ctx, opened?: Opened): Ctx;
  static guard(this: void, ctx: Reader, opened?: Opened): Reader;
  static guard(this: void, ctx: Ctx | Reader, opened?: Opened): Ctx | Reader {
    const meter = new Meter(ctx);
    const called = new Set<string>();
    const runQuery = async <
      Query extends
        | FunctionReference<"query", "public" | "internal">
        | FunctionReference_future<"query", "public" | "internal">,
    >(
      query: Query,
      ...args: ArgsAndOptions<Query, AdvancedRunQueryOptions>
    ): Promise<FunctionReturnType<Query>> => {
      await meter.#call(called, getFunctionName(query));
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
      await meter.#call(called, getFunctionName(mutation));
      Meter.#open(opened);
      return await ctx.runMutation(mutation, ...args);
    };
    return { ...ctx, runQuery, runMutation };
  }

  /** {@link Room} */
  static #open(this: void, opened: Opened | undefined): void {
    if (opened === undefined) return;
    if (opened.room !== undefined && opened.count >= opened.room)
      throw (opened.past ??= new ConvexError({
        code: "EMBEDDED_INADMISSIBLE",
        refusal: "limitExceeded",
        message: Limit.contexts(),
      }));
    opened.count += 1;
  }

  /** {@link Room}: a nested call's refusal of a context past its record's room or bound. */
  static past(this: void, error: unknown): Error | undefined {
    return error instanceof ConvexError &&
      typeof error.data === "object" &&
      error.data !== null &&
      Reflect.get(error.data, "message") === Limit.contexts()
      ? error
      : undefined;
  }

  async #call(called: Set<string>, name: string): Promise<void> {
    if (called.has(name)) return;
    await this.hold(Meter.CALL);
    called.add(name);
  }

  /** Refuse `limitExceeded`, naming the limit it would cross, unless the transaction holds `reserve` back. */
  async hold(reserve: Partial<Usage>): Promise<void> {
    Meter.held(await this.ctx.meta.getTransactionMetrics(), reserve);
  }

  /** {@link hold} of what `metrics` leave. */
  static held(this: void, metrics: TransactionMetrics, reserve: Partial<Usage>): void {
    const message = Meter.short(metrics, reserve);
    if (message === undefined) return;
    throw new ConvexError({ code: "EMBEDDED_INADMISSIBLE", refusal: "limitExceeded", message });
  }

  /**
   * Convex's text for the limit the transaction would cross were it to spend `reserve` now, or
   * nothing while it holds `reserve` back.
   */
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

  /** Whether the transaction still holds `reserve` back: false once it read into it. */
  async reserve(reserve: Partial<Usage>): Promise<boolean> {
    const left = Meter.#left(await this.ctx.meta.getTransactionMetrics(), reserve);
    return Limit.METRICS.every((metric) => left[metric] >= 0);
  }

  /**
   * How many documents the next range may take, up to `want`, past {@link STEP}; 0 once spent. A
   * component cannot bound a read by bytes (`paginate`, the one read that takes
   * `maximumBytesRead`, is refused outside the app as `PaginationUnsupportedInComponents` by every
   * released backend through `precompiled-2026-10-10-72ce13c`; convex-backend lifts that, and a
   * mutation's one-`paginate` rule, in `d7402d6a5` and `8449d41da`), so a
   * range takes only as many documents as fit what is left were each as large as a document may
   * be, read and then written; the range itself costs one index range.
   */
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

  /** {@link room} counted in parts each spending `each`, rather than in whole documents. */
  async parts(each: Partial<Usage>): Promise<number> {
    return this.count(each, Meter.plus(Meter.STEP, this.held));
  }

  /** How many parts each spending `each` the transaction holds past `reserve`. */
  async count(each: Partial<Usage>, reserve: Partial<Usage>): Promise<number> {
    return Meter.many(await this.ctx.meta.getTransactionMetrics(), each, reserve);
  }

  /** How many parts each spending `each` `metrics` hold past `reserve`. */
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

  /** Whether a step that reads and writes a whole document may no longer start. */
  async spent(): Promise<boolean> {
    return (await this.room(1)) === 0;
  }

  /**
   * The typed refusal `error` is, when it is Convex refusing the transaction past one of its
   * limits: a limit the metrics show crossed, else one only the text of an error from a nested
   * call names. A typed error is never one, and reads no metrics.
   */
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
      // A nested run past its own `transactionLimits` leaves the outer metrics uncrossed, so only
      // its text names the limit. That text is untrusted (an application can throw it), so the
      // refusal names Convex's own limit, as plain Convex refuses the run, never the message.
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

  /** {@link Settled}: a nested run ended by Convex's user timeout, which no metric shows. */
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
