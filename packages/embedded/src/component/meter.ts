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
  Adopted,
  Behind,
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
  Guarded,
  Replay,
  Room,
  Started,
  System,
  Viewed,
} from "../../../../docs/spec/runtime/limits/transactions.yaml";
import type { Nested, Uncharged } from "../../../../docs/spec/runtime/meta.yaml";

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

/** Held fields a record writes, and the rows they are of. */
export interface Counted {
  readonly fields: number;
  readonly rows: number;
}

/** {@link Counted} held fields, and those of them and of their rows the call's check read
 * started, whose holds write no start ({@link Meter.START}) and read what a start writes
 * ({@link Meter.RESUMED}). */
export interface Bodied extends Counted {
  /** {@link Replay}: the bytes of the rows a hold reads again, each once, and patches, once a
   * field it shows: Convex measures a patch's read of its row whole. */
  readonly bytes: number;
  readonly started: Resumed;
}

/** {@link Counted} started held fields and rows, and how many of the fields are maps. */
export interface Resumed extends Counted {
  readonly keyed: number;
}

/** {@link System}, {@link Room} */
export interface Opened {
  count: number;
  /** The contexts the push handed a record's replay, its transport among them; none for a call's first record. */
  room?: number;
  /** {@link Room}: failed by a context past the room, or by the run's own refusal, which fails
   * the record's run whole whatever a handler caught. */
  state: { kind: "open" } | { kind: "failed"; error: Error };
  /** {@link Guarded}: the modules a handler's check covered, each for the one call it checked. */
  covered?: Set<string>;
}

/**
 * Convex's `FUNCTION_LIMIT_WARNING_RATIO` (convex-backend `crates/common/src/knobs.rs`, 0.8 at
 * `1fe3f41997fe0174e78bc6e9faf24854c08d942b`): past it of any limit, Convex writes a warning to the
 * developer's function log (`crates/udf/src/warnings.rs` `approaching_limit_warning`).
 */
export const WARNING = 0.8;

/**
 * How convex-backend words a transaction past one of its limits, which carries no "This is a
 * Convex limit": a nested run past the `transactionLimits` its caller set, "Too many documents
 * read in a single function execution (limit: 48)", of bytes "(limit: 9227468 bytes)", and a write
 * past its documents or bytes, which a nested call's rollback leaves no metric showing, "(limit:
 * 16000)" and "(limit: 16 MiB)" (convex-backend `database/src/writes.rs` `Writes::update`).
 */
const NESTED = /in a single function execution \(limit: \d+(\.\d)?( bytes| [KMG]i?B)?\)/;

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
   * {@link Replay}: what a push reads after a replay to settle the record refused, a call of the
   * component's module its admit loaded at the call's start, which spends that module's context
   * again as it starts ({@link Guarded}), on the admission row the call holds: a new replica's last
   * ancestry row, or a resent record's receipt. A refused replay's writes roll back and its reads
   * stay counted, so only reads are reserved.
   */
  static readonly SETTLE: Partial<Usage> = {
    documentsRead: LIMITS.settleDocumentsRead,
    bytesRead: LIMITS.settleBytesRead,
    databaseQueries: LIMITS.settleIndexRanges,
  };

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
   * fields name, whether each stands ({@link Collected}): one stale read of them all, which reads
   * no row in its transaction.
   */
  static gone(this: void, named: boolean): Partial<Usage> {
    return named ? { databaseQueries: LIMITS.staleIndexRanges } : {};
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
   * the modules it imports, which Convex merges into the transaction at every call as it applies
   * the reads that built the module's reused context (`callIndexRanges`, measured on a cloud
   * deployment), held back past each. A nested call that crosses a limit there fails the whole
   * transaction, uncatchably
   * (convex-backend `isolate/src/environment/udf/async_syscall.rs` `run_udf` upgrades its error to
   * a system error), so none starts without it ({@link guard}).
   */
  static readonly CALL: Partial<Usage> = { databaseQueries: LIMITS.callIndexRanges };

  /**
   * {@link Replay}: what the first settle of a call that made no admit reads and writes before its
   * own work, the admit's terms as the device's meter predicts them: the component's load, the
   * state's stamp row and the replica's admission row, its root's last ancestry row, and the stamp
   * itself while the push names no epoch (`stamping`).
   */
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

  /**
   * {@link Replay}: what a log of `records` records spends in the transaction of the replay that
   * makes it, a call of the component's module that adds `load` as it starts ({@link Guarded}): the
   * admit where the call made none (`admits`, the component's load among its terms) and each
   * record's settle. A record's run holds it back past its handler, for a replay's log starts on
   * what its transaction has left, not on what the push holds back outside it; where the record
   * renders, its run holds back `fields.rendered` too, the module's second call, which adds `load`
   * again (`Run.owe`).
   */
  static log(
    this: void,
    load: Partial<Usage>,
    admits: Partial<Usage>,
    records: number,
  ): Partial<Usage> {
    return Meter.plus(Meter.max(load, admits), Meter.times(Meter.SETTLE, records));
  }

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

  /**
   * {@link Replay}: what a record's log spends fencing a row its run wrote plainly ({@link Fence}):
   * the fence's insert, a component row, which reads nothing, and its entry in the pass that
   * deletes the fences it supersedes, no larger than one. The device's meter holds the same
   * (`crates/kernel/src/handlers/meter.rs`, `FENCE`).
   */
  static readonly FENCE: Partial<Usage> = {
    documentsWritten: 1,
    bytesWritten: 2 * LIMITS.componentRowBytes,
  };

  /**
   * {@link Replay}, {@link Collected}: what a record's log spends for each pass its fences enter
   * past their entries, the pass's marker and its schedule; a pass holds `arrayItems` entries, the
   * bound `Collect.fenced` splits on. The device's meter holds the same
   * (`crates/kernel/src/handlers/meter.rs`, `FENCES`).
   */
  static readonly FENCES: Partial<Usage> = {
    documentsWritten: 1,
    bytesWritten: LIMITS.componentRowBytes,
    functionsScheduled: 1,
    scheduledFunctionArgsBytes: LIMITS.stepArgumentBytes,
  };

  /**
   * {@link Fence}: what a hosted run's log reads of a row it fences past {@link FENCE}, the row's
   * newest fence, which names whether an earlier call of the log in its transaction fenced it.
   */
  static readonly UNFENCED: Partial<Usage> = {
    databaseQueries: 1,
    documentsRead: 1,
    bytesRead: LIMITS.componentRowBytes,
  };

  /** {@link Replay}: what a record's log spends fencing `rows` rows ({@link FENCE}, {@link FENCES}). */
  static fences(this: void, rows: number): Partial<Usage> {
    return Meter.plus(
      Meter.times(Meter.FENCE, rows),
      Meter.times(Meter.FENCES, Math.ceil(rows / LIMITS.arrayItems)),
    );
  }

  /** {@link Started}, of a record whose lookup reads `spans`: a range each, and each page within. */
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

  /** {@link Replay}: of `heldFieldDocumentsWritten`, what only a hold's start writes: the
   * dictionary entry of the row value's adoption and the patch of the value into its row
   * ({@link Begun}); a started field's hold writes its control and its writer's entry. The
   * device's meter holds the same (`crates/kernel/src/handlers/meter.rs`, `START`). */
  static readonly START = 2;

  /** {@link Replay}: the range a held field's hold reads alone, its log past its control's cursor
   * (`component/chunked/store.ts`). The device's meter holds the same
   * (`crates/kernel/src/handlers/meter.rs`, `LOGGED`). */
  static readonly LOGGED = 1;

  /** {@link Replay}: what a started field's hold reads past an unstarted one's ({@link Begun}): its
   * control, read alone by its field and again by its `_id` as the hold patches it (convex-backend
   * `patch_inner` reads through `get_inner`), which an unstarted field's start writes rather than
   * reads, and of a map's,
   * its entries' slots once more (`component/chunked/reads.ts`, `by_field`). The writer's
   * dictionary entry its check read beside the control the hold takes unread while the control
   * stands at that version ({@link Hold}), and its row's adoption log it reads only where the
   * control counts one, which a view logging one raises in its transaction ({@link Adopted}). A
   * device, which cannot know the deployment has not collected a start since, holds them for every
   * field (`crates/kernel/src/handlers/meter.rs`, `RESUMED_*`). */
  static readonly RESUMED: Pick<Resumed, "fields" | "keyed"> = { fields: 2, keyed: 1 };

  /** {@link Replay}: what the call's check reads of an unstarted field's row in its transaction past
   * the row's term: the row's controls again, its stale snapshot trusted for none of them
   * ({@link Behind}); its read of the row, where that snapshot is older than the transaction's, is
   * the row term's interval, which the hold's patch reads again at no cost. A started row's check
   * reads nothing in it while its stale snapshot is trusted; a check that reads one again there
   * spends from the transaction, as Convex counts it, under what its record holds back for the rest
   * ({@link Viewed}). The device holds a started field's {@link RESUMED} instead, which is no less
   * a row (`crates/kernel/src/handlers/meter.rs`). */
  static readonly UNSTARTED = 1;

  /** {@link Replay}: what an unstarted text field's hold read past its log as it started the field
   * ({@link Begun}) in process, its maps (`by_inc`), the writer's dictionary entry (`by_writer`)
   * and the writer's own rows (`by_own`, `component/chunked/reads.ts`), a range each
   * (`bench-core scale roomless`, `saves`, 2026-12-03), and a list's without ids none (the oracle's
   * `carry wide`). The device's meter holds it for every field it writes
   * (`crates/kernel/src/handlers/meter.rs`, `STARTS`), and a handler's metrics show it spent as its
   * run writes an unstarted field (`server/call.ts`, `#shown`); the call holds back what the
   * oracle measured of a field's kind, none. */
  static readonly STARTS = 3;

  /** {@link Replay}, {@link Hold}: what a hold folding its row's own records reads past its
   * field's, the row's control, whether the row's settle narrows or failed
   * (`component/chunked/store.ts`, `narrowed`), a range a row however many of its fields the hold
   * folds, for the call's store reads it once a row. The device's meter holds the same on its row's
   * first field (`crates/kernel/src/handlers/meter.rs`, `NARROWED`). */
  static readonly NARROWED = 1;

  /** {@link Replay}: of {@link chunks}, what the call's check of `read`'s fields reads in its
   * transaction: each unstarted row and {@link UNSTARTED}. */
  static checks(this: void, read: Counted & { readonly started: Counted }): Partial<Usage> {
    const unstarted = read.rows - read.started.rows;
    return unstarted <= 0
      ? {}
      : { databaseQueries: unstarted * (LIMITS.heldRowIndexRanges + Meter.UNSTARTED) };
  }

  /** {@link Replay}: of {@link chunks}, what a record's handler leaves unheld, for its call counts
   * it spent before the handler's limits cap it: the hold's read of each of `read`'s rows, which a
   * record whose handler writes the row reads first, Convex counting a document once a
   * transaction, and each unstarted row's {@link UNSTARTED}, which the call's check reads in its
   * transaction after the limits are taken and before the call starts, Convex capping a call at
   * what its transaction spent as it starts plus its limits (convex-backend
   * `Transaction::set_transaction_limits`). The handler runs under limits that leave it these, its
   * metrics leaving that read of each held row neither it nor a record of its call before it wrote,
   * and its replay refuses the record where its handler read past it (`server/run.ts`, `owe`). */
  static written(this: void, read: Counted & { readonly started: Counted }): Partial<Usage> {
    const unstarted = read.rows - read.started.rows;
    return read.rows === 0
      ? {}
      : {
          databaseQueries:
            read.rows * LIMITS.heldRowIndexRanges + Math.max(0, unstarted) * Meter.UNSTARTED,
        };
  }

  /**
   * {@link Replay}: what the push spends for a record writing `read.fields` fields held as chunks,
   * of `read.rows` rows, past its handler: the call's stale row read and check before it, the
   * call's `chunks/log` and `chunks/hold` after it, and each row's ranges its fields share; and `born.fields` of `born.rows` rows its run inserts, bare, which
   * spend only the check's read of the row the insert wrote, a document and no range, for the
   * insert's own id range holds it ({@link Born}); with what the call reads and
   * writes once beside its fields where `once`, the one wake of every row it logs among them. The device's meter predicts the same terms for
   * each record (`crates/kernel/src/handlers/meter.rs`, `merged`).
   */
  static chunks(this: void, read: Bodied, born: Counted, once: boolean): Partial<Usage> {
    const fields = read.fields + born.fields;
    if (fields === 0) return {};
    const first = once ? 1 : 0;
    return {
      databaseQueries:
        first * LIMITS.heldIndexRanges +
        read.rows * (LIMITS.heldRowIndexRanges + Meter.NARROWED) +
        read.fields * Meter.LOGGED +
        (read.rows - read.started.rows) * Meter.UNSTARTED +
        read.started.fields * Meter.RESUMED.fields +
        read.started.keyed * Meter.RESUMED.keyed,
      documentsRead:
        first * LIMITS.heldDocumentsRead + read.fields * LIMITS.heldFieldDocumentsRead + born.rows,
      bytesRead:
        first * LIMITS.heldBytesRead + read.fields * LIMITS.heldFieldBytesRead + read.bytes,
      documentsWritten:
        first * LIMITS.heldDocumentsWritten +
        read.fields * LIMITS.heldFieldDocumentsWritten -
        read.started.fields * Meter.START,
      bytesWritten: first * LIMITS.heldBytesWritten + read.fields * LIMITS.heldFieldBytesWritten,
      functionsScheduled: first,
      scheduledFunctionArgsBytes: read.fields * LIMITS.stepArgumentBytes,
    };
  }

  /** `held`: what {@link room} keeps back past {@link STEP}, {@link LINE} for a later step. */
  constructor(
    private readonly ctx: { meta: QueryMeta },
    private readonly held: Partial<Usage> = {},
  ) {}

  /**
   * What the transaction may still spend of each metric less `reserve`, never below none: the
   * limits a nested call runs under, its module's context among what it spends, since Convex sets
   * a call's limits before its context runs ({@link Guarded}), so what the caller held back past
   * it stays held.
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

  /** `metrics` with `reserve` held back of what each metric has left, never below none. */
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

  /**
   * {@link Nested}: `metrics` as a call handed `budget` starts under them, each metric it names left
   * no more than the budget (convex-backend `TransactionLimits::from_budget`).
   */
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

  /**
   * {@link Nested}: of `standing`, what plain Convex's run read and this one did not as a call
   * handed `budget` starts, what the call's run still counts: Convex caps the call at what the
   * transaction spent as it started and the budget, which `standing` leaves alone, so only what
   * the room `metrics` show past the budget does not absorb.
   */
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

  /** Per metric, `a` and `b` together. */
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

  /**
   * `ctx` whose every nested call starts only while the transaction holds back what `loads` counts
   * the module it reaches to add, and is refused `limitExceeded` otherwise, typed and catchable,
   * naming the limit it would cross, for each call spends its module's context again as it starts;
   * a call a handler's check covered is not checked twice, a call of one of `settles`, which the
   * push holds back what they spend for (its settles, {@link SETTLE}, and its births,
   * {@link born}), starts on that reserve, and a query on a stale snapshot, whose context its own
   * transaction spends ({@link Uncharged}), starts free.
   */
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

  /** {@link Room}: a nested call's refusal of a context past its record's room or bound. */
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

  /** The function a reference names: its `module:name`, a component's reference path, or its handle. */
  static #path(this: void, reference: unknown): string {
    const { name, reference: path, functionHandle } = getFunctionAddress(reference);
    return (typeof name === "string" ? name : undefined) ?? path ?? functionHandle ?? "";
  }

  /**
   * The module a function reference names, which Convex loads once a transaction: an
   * application function's `module:name`, or a component's `_reference/childComponent/<path>`,
   * which `getFunctionName` refuses.
   */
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
