import type { Value as ConvexValue } from "convex/values";

import { EmbeddedInadmissibleError } from "../lib/error";
import { LIMITS } from "../lib/limits";
import { DocumentSize } from "../lib/size";
import type { StoreBinding } from "../storage/binding";
import type { TableDef } from "../storage/types";
import { FIRST, type Interval, Intervals, LAST, type End } from "./intervals";
import { Journal } from "./journal";
import { StoredMark, Value } from "./value";

/** convex-backend `crates/database/src/reads.rs` `OVER_LIMIT_HELP`. */
const OVER_LIMIT_HELP =
  "Consider using smaller limits in your queries, paginating your queries, or using indexed queries with a selective index range expressions.";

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
 * Convex's text, as the deployment refuses the replay or hosted call crossing it.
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
  /** The documents one execution reads, which also bounds a page's `numItems`. */
  static readonly ROWS = LIMITS.documentsRead;
  static readonly BYTES = LIMITS.bytesRead;
  private documentsRead = 0;
  private bytesRead = 0;
  private documentsWritten = 0;
  private bytesWritten = 0;
  private functionsScheduled = 0;
  private scheduledBytes = 0;
  private ranges = 0;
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

  /** A row an index read of `def` yielded, before any filter tests it. */
  read(def: TableDef, row: object): void {
    if (def.name.startsWith("_")) return;
    this.charge(def, 1, this.document(def, row));
  }

  /**
   * `rows` rows an index read of `def` yielded, before any filter, `bytes` their size as the
   * deployment holds them.
   */
  charge(def: TableDef, rows: number, bytes: number): void {
    if (def.name.startsWith("_")) return;
    const documents = this.documentsRead;
    const read = this.bytesRead;
    this.reads.record(() => {
      this.documentsRead = documents;
      this.bytesRead = read;
    });
    this.documentsRead += rows;
    this.bytesRead += bytes;
    if (this.documentsRead > LIMITS.documentsRead)
      Meter.refuse(
        `Too many documents read in a single function execution (limit: ${LIMITS.documentsRead}). ${OVER_LIMIT_HELP}`,
      );
    if (this.bytesRead > LIMITS.bytesRead)
      Meter.refuse(
        `Too many bytes read in a single function execution (limit: ${LIMITS.bytesRead} bytes). ${OVER_LIMIT_HELP}`,
      );
  }

  /** What the transaction may still read before Convex refuses it. */
  get budget(): { rows: number; bytes: number } {
    return {
      rows: LIMITS.documentsRead - this.documentsRead,
      bytes: LIMITS.bytesRead - this.bytesRead,
    };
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
    this.reads.record(() => {
      ids.delete(id);
      this.ranges -= 1;
    });
    this.counted(1);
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
      this.ranges -= 1 - merged.length;
    });
    this.counted(1 - merged.length);
  }

  /**
   * One insert, patch, replace or delete of `def`, leaving a row `size` bytes long but its `_id`
   * (`RowData.bytes`; none for a delete).
   */
  write(def: TableDef, size: number | undefined): void {
    const documents = this.documentsWritten;
    const bytes = this.bytesWritten;
    this.documentsWritten += 1;
    this.bytesWritten += size === undefined ? 0 : size + DocumentSize.id(this.hosted(def));
    this.journal?.record(() => {
      this.documentsWritten = documents;
      this.bytesWritten = bytes;
    });
    if (this.documentsWritten > LIMITS.documentsWritten)
      Meter.refuse(
        `Too many writes in a single function execution (limit: ${LIMITS.documentsWritten})`,
      );
    if (this.bytesWritten > LIMITS.bytesWritten)
      Meter.refuse("Too many bytes written in a single function execution (limit: 16 MiB)");
  }

  /** One scheduled function, refused before it counts, as Convex checks before it schedules. */
  schedule(args: ConvexValue): void {
    const size = DocumentSize.value([args]);
    if (this.functionsScheduled >= LIMITS.functionsScheduled)
      Meter.refuse(
        `Too many functions scheduled by this mutation (limit: ${LIMITS.functionsScheduled})`,
      );
    if (this.scheduledBytes + size > LIMITS.scheduledArgumentBytes)
      Meter.refuse(
        `Too large total size of the arguments of scheduled functions from this mutation (limit: ${LIMITS.scheduledArgumentBytes} bytes)`,
      );
    const functions = this.functionsScheduled;
    const bytes = this.scheduledBytes;
    this.functionsScheduled += 1;
    this.scheduledBytes += size;
    this.journal?.record(() => {
      this.functionsScheduled = functions;
      this.scheduledBytes = bytes;
    });
  }

  private counted(added: number): void {
    this.ranges += added;
    if (this.ranges > LIMITS.indexRanges)
      Meter.refuse(
        `Too many reads in a single function execution (limit: ${LIMITS.indexRanges}). ${OVER_LIMIT_HELP}`,
      );
  }

  /**
   * A document's size as Convex measures it (`DocumentSize`), its `_id` the hosted id
   * the deployment holds the row under, since that is the document it counts.
   */
  private document(def: TableDef, row: object): number {
    const stored: unknown = Reflect.get(row, Value.stored);
    if (stored instanceof StoredMark) {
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

  private static refuse(message: string): never {
    throw new EmbeddedInadmissibleError("limitExceeded", { message });
  }

  // Every row the meter sees is a checked Convex document: the store's, or one a write staged.
  private static convex(row: object): Record<string, ConvexValue>;
  private static convex(row: object): unknown {
    return row;
  }
}
