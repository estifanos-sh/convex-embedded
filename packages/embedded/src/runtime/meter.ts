import type { TransactionLimits, TransactionMetric, TransactionMetrics } from "convex/server";
import type { Value as ConvexValue } from "convex/values";

import { EmbeddedInvalidArgumentError } from "../lib/error";
import { Limit, type Metric, type Usage } from "../lib/limit";
import { LIMITS } from "../lib/limits";
import { DocumentSize } from "../lib/size";
import type { StoreBinding } from "../storage/binding";
import type { RunRoom } from "../storage/call";
import type { TableDef } from "../storage/types";
import { FIRST, type Interval, Intervals, LAST, type End } from "./intervals";
import { Journal } from "./journal";
import { Stored } from "../lib/stored";

/** The metrics a read spends, which a nested run's rewind restores. */
const READS: ReadonlySet<Metric> = new Set(["documentsRead", "bytesRead", "databaseQueries"]);

/**
 * The file storage metrics Convex reports beside the others (convex-backend `tx_metrics`; convex-js
 * keeps them `@internal`), which no query or mutation spends: only an action reads or stores a
 * file's bytes.
 */
type File = "filesWritten" | "fileWriteBytes" | "filesRead" | "fileReadBytes";

const FILES: readonly File[] = ["filesWritten", "fileWriteBytes", "filesRead", "fileReadBytes"];

/** What `getTransactionMetrics` answers: every metric convex-backend's `tx_metrics` writes. */
export type Metrics = TransactionMetrics & Readonly<Record<File, TransactionMetric>>;

interface Span {
  lower: End;
  upper: End;
}

/**
 * What one transaction has read, written and scheduled, counted as convex-backend counts it and
 * refused where it refuses. A row is charged as an index yields it, before any filter
 * (`query/index_range.rs` `start_next`); a `get`, and each row a search returns, reads one point of
 * its table's id index (`transaction.rs` `get_inner_with_ts`); an index read files the keys it
 * walked, from its start to past its last row or to its end once it ran out, and the index ranges
 * counted are the disjoint spans those leave per index (`reads.rs` `record_indexed_directly`). A
 * write counts once whatever it rewrites, at its new document's size (`writes.rs` `update`), and
 * a scheduled function at its arguments' size (`model/src/scheduled_jobs/mod.rs`
 * `check_scheduling_limits`). Crossing one is `EMBEDDED_INADMISSIBLE` `limitExceeded` with
 * Convex's text ({@link Limit}), as the deployment refuses the replay or hosted call crossing it.
 *
 * A system table's documents (`_storage`, `_scheduled_functions`) count toward its index ranges
 * and never toward the documents and bytes read, which Convex counts for user tables alone
 * (`reads.rs` `record_read_document` keeps them in `system_tx_size`, unchecked). A document is
 * measured with the hosted `_id` its table's rows hold on the deployment (`id.hosted.length`).
 *
 * Reads stay counted when a nested mutation rolls back, as Convex keeps a sub-transaction's read
 * set; writes and schedules roll back with it, through the transaction's journal. A nested
 * query's run that runs again to build a field it missed rewinds its reads ({@link mark}), since
 * the deployment runs it once.
 */
export class Meter {
  readonly #used: Record<Metric, number> = {
    documentsRead: 0,
    bytesRead: 0,
    databaseQueries: 0,
    documentsWritten: 0,
    bytesWritten: 0,
    functionsScheduled: 0,
    scheduledFunctionArgsBytes: 0,
  };
  /** The limit in force on each metric: Convex's, or less inside a nested call's budget. */
  #limits: Record<Metric, number> = { ...Limit.OF };
  #files: Record<File, number> = {
    filesWritten: LIMITS.filesWritten,
    fileWriteBytes: LIMITS.fileWriteBytes,
    filesRead: LIMITS.filesRead,
    fileReadBytes: LIMITS.fileReadBytes,
  };
  private readonly points = new Map<string, Set<string>>();
  private readonly spans = new Map<string, Span[]>();
  /** Each table's hosted id length, read once a transaction. */
  private readonly ids = new Map<string, number>();
  /** The size of each frozen row the meter has measured, which no later read can change. */
  private readonly sizes = new WeakMap<object, number>();
  /** The undo log of reads, recording once a nested run marks a point to rewind to. */
  private readonly reads = new Journal();

  constructor(
    private readonly store: Pick<StoreBinding, "id">,
    private readonly journal?: Journal,
  ) {}

  /** A point a nested run's reads can be rewound to. */
  mark(): number {
    return this.reads.mark();
  }

  /** Forgets every read since `mark`: a run that runs again counts afresh. */
  rewind(mark: number): void {
    this.reads.rewind(mark);
  }

  /**
   * Spends `cost`, then refuses at the first metric past its limit, as Convex counts a read or a
   * write before it checks it. A read's spending is undone by {@link rewind}, a write's and a
   * schedule's by the transaction's journal.
   */
  charge(cost: Partial<Usage>): void {
    for (const metric of Limit.METRICS) {
      const added = cost[metric];
      if (added !== undefined) this.spend(metric, added);
    }
    for (const metric of Limit.METRICS) if (cost[metric] !== undefined) this.check(metric);
  }

  /** Adds `added` to `metric`, its undo recorded only where a rewind or rollback may run it. */
  private spend(metric: Metric, added: number): void {
    const was = this.#used[metric];
    const journal = READS.has(metric) ? this.reads : this.journal;
    if (journal?.recording)
      journal.record(() => {
        this.#used[metric] = was;
      });
    this.#used[metric] = was + added;
  }

  private check(metric: Metric): void {
    const limit = this.#limits[metric];
    if (this.#used[metric] > limit) Limit.refuse(metric, limit);
  }

  /** Refuses, spending nothing, when `cost` would carry a metric past its limit. */
  reserve(cost: Partial<Usage>): void {
    for (const metric of Limit.METRICS) {
      const limit = this.#limits[metric];
      if (this.#used[metric] + (cost[metric] ?? 0) > limit) Limit.refuse(metric, limit);
    }
  }

  /** What the transaction may still spend of each metric before Convex refuses it. */
  residual(): Usage {
    const left = { ...this.#used };
    for (const metric of Limit.METRICS) left[metric] = this.#limits[metric] - this.#used[metric];
    return left;
  }

  /**
   * What `ctx.meta.getTransactionMetrics()` answers: each metric's use and what is left of the
   * limit in force, in the order convex-backend's `tx_metrics` writes them.
   */
  metrics(): Metrics {
    const used = this.#used;
    const limits = this.#limits;
    const metric = (spent: number, limit: number): TransactionMetric => ({
      used: spent,
      remaining: limit - spent,
    });
    return {
      bytesRead: metric(used.bytesRead, limits.bytesRead),
      bytesWritten: metric(used.bytesWritten, limits.bytesWritten),
      databaseQueries: metric(used.databaseQueries, limits.databaseQueries),
      documentsRead: metric(used.documentsRead, limits.documentsRead),
      documentsWritten: metric(used.documentsWritten, limits.documentsWritten),
      functionsScheduled: metric(used.functionsScheduled, limits.functionsScheduled),
      scheduledFunctionArgsBytes: metric(
        used.scheduledFunctionArgsBytes,
        limits.scheduledFunctionArgsBytes,
      ),
      filesWritten: metric(0, this.#files.filesWritten),
      fileWriteBytes: metric(0, this.#files.fileWriteBytes),
      filesRead: metric(0, this.#files.filesRead),
      fileReadBytes: metric(0, this.#files.fileReadBytes),
    };
  }

  /**
   * Runs a nested call under `budget`, its `transactionLimits` (convex-backend
   * `TransactionLimits::from_budget`): each metric it names may grow by at most that much past
   * what the transaction has spent, never past the limit already in force, and the limits in force
   * before come back when the call ends, however it ends.
   */
  async within<T>(budget: TransactionLimits | undefined, run: () => Promise<T>): Promise<T> {
    if (budget === undefined) return await run();
    if (typeof budget !== "object" || budget === null)
      throw new EmbeddedInvalidArgumentError("transactionLimits must be an object");
    const limits = { ...this.#limits };
    const files = { ...this.#files };
    for (const metric of Limit.METRICS) {
      const amount = Meter.amount(budget, metric);
      if (amount !== undefined)
        this.#limits[metric] = Math.min(this.#used[metric] + amount, this.#limits[metric]);
    }
    for (const file of FILES) {
      const amount = Meter.amount(budget, file);
      if (amount !== undefined) this.#files[file] = Math.min(amount, this.#files[file]);
    }
    try {
      return await run();
    } finally {
      this.#limits = limits;
      this.#files = files;
    }
  }

  /**
   * The meter of a query a mutation runs on a stale snapshot (convex-backend
   * `clone_for_snapshot_query`): the limits in force and the functions scheduled carry over, its
   * reads and writes start from none, and nothing it reads is charged to the mutation.
   */
  stale(): Meter {
    const meter = new Meter(this.store);
    meter.#limits = { ...this.#limits };
    meter.#files = { ...this.#files };
    meter.#used.functionsScheduled = this.#used.functionsScheduled;
    meter.#used.scheduledFunctionArgsBytes = this.#used.scheduledFunctionArgsBytes;
    return meter;
  }

  /** The amount `budget` names for `metric`, refused unless a count Convex can hold. */
  private static amount(budget: TransactionLimits, metric: Metric | File): number | undefined {
    const amount: unknown = Reflect.get(budget, metric);
    if (amount === undefined) return undefined;
    if (typeof amount !== "number" || !Number.isSafeInteger(amount) || amount < 0)
      throw new EmbeddedInvalidArgumentError(
        `transactionLimits.${metric} must be a non-negative integer`,
      );
    return amount;
  }

  /** A row an index read of `def` yielded, before any filter tests it. */
  read(def: TableDef, row: object): void {
    if (def.name.startsWith("_")) return;
    const bytes = this.document(def, row);
    this.spend("documentsRead", 1);
    this.spend("bytesRead", bytes);
    this.check("documentsRead");
    this.check("bytesRead");
  }

  /**
   * `rows` rows an index read of `def` yielded, before any filter, `bytes` their size as the
   * deployment holds them.
   */
  rows(def: TableDef, rows: number, bytes: number): void {
    if (def.name.startsWith("_")) return;
    this.spend("documentsRead", rows);
    this.spend("bytesRead", bytes);
    this.check("documentsRead");
    this.check("bytesRead");
  }

  /** The length of the hosted ids `def`'s rows hold, which a document is measured with. */
  hosted(def: TableDef): number {
    // A device table's rows are measured with the shortest id, as the store answers for it.
    if (def.placement !== "replicated") return LIMITS.shortestId;
    let length = this.ids.get(def.name);
    if (length === undefined)
      this.ids.set(def.name, (length = this.store.id.hosted.length(def.name)));
    return length;
  }

  /** A point read of `id` in `table`, the row it found charged once it is read. */
  point(table: string, id: string): void {
    let ids = this.points.get(table);
    if (ids === undefined) this.points.set(table, (ids = new Set()));
    if (ids.has(id)) return;
    ids.add(id);
    if (this.reads.recording)
      this.reads.record(() => {
        ids.delete(id);
      });
    this.spend("databaseQueries", 1);
    this.check("databaseQueries");
  }

  /**
   * Files the keys one read of `index` walked. The spans of an index stay sorted and disjoint,
   * so filing one merges the spans it overlaps or touches: a binary search and a splice of at most
   * the index-range limit.
   */
  range(table: string, index: string, interval: Interval): void {
    const key = `${table}\u0000${index}`;
    let spans = this.spans.get(key);
    if (spans === undefined) this.spans.set(key, (spans = []));
    const span: Span = { lower: interval.lower ?? FIRST, upper: interval.upper ?? LAST };
    let low = 0;
    let high = spans.length;
    while (low < high) {
      const middle = (low + high) >>> 1;
      const at = spans[middle];
      if (at !== undefined && Intervals.compare(at.upper, span.lower) < 0) low = middle + 1;
      else high = middle;
    }
    let end = low;
    for (let at = spans[end]; at !== undefined; at = spans[++end]) {
      if (Intervals.compare(at.lower, span.upper) > 0) break;
      if (Intervals.compare(at.lower, span.lower) < 0) span.lower = at.lower;
      if (Intervals.compare(at.upper, span.upper) > 0) span.upper = at.upper;
    }
    const merged = spans.splice(low, end - low, span);
    this.reads.record(() => {
      spans.splice(low, 1, ...merged);
    });
    this.charge({ databaseQueries: 1 - merged.length });
  }

  /**
   * A row a get, patch, replace or delete of \`def\` found, \`bytes\` its size as Convex counts the
   * document the deployment holds, as the run measured it.
   */
  found(def: TableDef, bytes: number): void {
    this.rows(def, 1, bytes);
  }

  /** One insert, patch, replace or delete, leaving a document \`bytes\` long (none for a delete). */
  write(bytes: number): void {
    this.charge({ documentsWritten: 1, bytesWritten: bytes });
  }

  /** What the transaction may still read and write, in bytes: a write past either stages nothing. */
  room(): RunRoom {
    const left = this.residual();
    return { read: Meter.bytes(left.bytesRead), written: Meter.bytes(left.bytesWritten) };
  }

  /** \`bytes\` as the run's room carries it, a four-byte count. */
  private static bytes(bytes: number): number {
    return Math.min(Math.max(bytes, 0), 0xffff_ffff);
  }

  /** One scheduled function, refused before it counts, as Convex checks before it schedules. */
  schedule(args: ConvexValue): void {
    const cost = { functionsScheduled: 1, scheduledFunctionArgsBytes: DocumentSize.value([args]) };
    this.reserve(cost);
    this.charge(cost);
  }

  /**
   * A document's size as Convex measures it (`DocumentSize`), its `_id` the hosted id
   * the deployment holds the row under, since that is the document it counts.
   */
  private document(def: TableDef, row: object): number {
    const stored = Stored.read(row);
    if (stored !== undefined) {
      const id: unknown = Reflect.get(row, "_id");
      return (
        stored.size +
        DocumentSize.id(this.hosted(def)) -
        (typeof id === "string" ? DocumentSize.id(id.length) : 0)
      );
    }
    const frozen = Object.isFrozen(row);
    const known = frozen ? this.sizes.get(row) : undefined;
    if (known !== undefined) return known;
    const size = this.measure(def, row);
    if (frozen) this.sizes.set(row, size);
    return size;
  }

  private measure(def: TableDef, row: object): number {
    const value = Meter.convex(row);
    const id = value["_id"];
    const size = DocumentSize.value(value) + DocumentSize.id(this.hosted(def));
    return typeof id === "string" ? size - DocumentSize.id(id.length) : size;
  }

  // Every row the meter sees is a checked Convex document: the store's, or one a write staged.
  private static convex(row: object): Record<string, ConvexValue>;
  private static convex(row: object): unknown {
    return row;
  }
}
