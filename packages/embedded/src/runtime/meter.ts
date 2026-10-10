import { getConvexSize, type Value } from "convex/values";

import { EmbeddedInadmissibleError } from "../lib/error";
import { FIRST, type Interval, Intervals, LAST, type End } from "./intervals";
import type { Journal } from "./journal";

/**
 * Convex's limits on one function execution (convex-backend `common/src/knobs.rs`
 * `TRANSACTION_MAX_READ_SIZE_ROWS`, `TRANSACTION_MAX_READ_SIZE_BYTES`,
 * `TRANSACTION_MAX_READ_SET_INTERVALS`, `TRANSACTION_MAX_NUM_USER_WRITES`,
 * `TRANSACTION_MAX_USER_WRITE_SIZE_BYTES`, `TRANSACTION_MAX_NUM_SCHEDULED`,
 * `TRANSACTION_MAX_SCHEDULED_TOTAL_ARGUMENT_SIZE_BYTES`;
 * https://docs.convex.dev/production/state/limits).
 */
const DOCUMENTS_READ = 32_000;
const BYTES_READ = 16 * 1024 * 1024;
const INDEX_RANGES = 4_096;
const DOCUMENTS_WRITTEN = 16_000;
const BYTES_WRITTEN = 16 * 1024 * 1024;
const FUNCTIONS_SCHEDULED = 1_000;
const SCHEDULED_ARGUMENT_BYTES = 16 * 1024 * 1024;

/** convex-backend `crates/database/src/reads.rs` `OVER_LIMIT_HELP`. */
const OVER_LIMIT_HELP =
  "Consider using smaller limits in your queries, paginating your queries, or using indexed queries with a selective index range expressions.";

/** The size Convex gives an `_id` it mints: convex-js `values/size.ts` `SYSTEM_FIELD_ID_ESTIMATE`. */
const HOSTED_ID = 38;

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
 * Reads stay counted when a nested mutation rolls back, as Convex keeps a sub-transaction's read
 * set; writes and schedules roll back with it, through the transaction's journal.
 */
export class Meter {
  /** The documents one execution reads, which also bounds a page's `numItems`. */
  static readonly ROWS = DOCUMENTS_READ;
  static readonly BYTES = BYTES_READ;
  private documentsRead = 0;
  private bytesRead = 0;
  private documentsWritten = 0;
  private bytesWritten = 0;
  private functionsScheduled = 0;
  private scheduledBytes = 0;
  private ranges = 0;
  private readonly points = new Map<string, Set<string>>();
  private readonly spans = new Map<string, Span[]>();

  constructor(private readonly journal?: Journal) {}

  /** A row an index read yielded, before any filter tests it. */
  read(row: object): void {
    this.documentsRead += 1;
    this.bytesRead += Meter.document(row);
    if (this.documentsRead > DOCUMENTS_READ)
      Meter.refuse(
        `Too many documents read in a single function execution (limit: ${DOCUMENTS_READ}). ${OVER_LIMIT_HELP}`,
      );
    if (this.bytesRead > BYTES_READ)
      Meter.refuse(
        `Too many bytes read in a single function execution (limit: ${BYTES_READ} bytes). ${OVER_LIMIT_HELP}`,
      );
  }

  /** A point read of `id` in `table`, the row it found charged once it is read. */
  point(table: string, id: string): void {
    let ids = this.points.get(table);
    if (ids === undefined) this.points.set(table, (ids = new Set()));
    if (ids.has(id)) return;
    ids.add(id);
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
    spans.splice(low, end - low, span);
    this.counted(1 - (end - low));
  }

  /** One insert, patch, replace or delete, leaving `row` (none for a delete). */
  write(row: object | undefined): void {
    const documents = this.documentsWritten;
    const bytes = this.bytesWritten;
    this.documentsWritten += 1;
    this.bytesWritten += row === undefined ? 0 : Meter.document(row);
    this.journal?.record(() => {
      this.documentsWritten = documents;
      this.bytesWritten = bytes;
    });
    if (this.documentsWritten > DOCUMENTS_WRITTEN)
      Meter.refuse(`Too many writes in a single function execution (limit: ${DOCUMENTS_WRITTEN})`);
    if (this.bytesWritten > BYTES_WRITTEN)
      Meter.refuse("Too many bytes written in a single function execution (limit: 16 MiB)");
  }

  /** One scheduled function, refused before it counts, as Convex checks before it schedules. */
  schedule(args: Value): void {
    const size = getConvexSize([args]);
    if (this.functionsScheduled >= FUNCTIONS_SCHEDULED)
      Meter.refuse(`Too many functions scheduled by this mutation (limit: ${FUNCTIONS_SCHEDULED})`);
    if (this.scheduledBytes + size > SCHEDULED_ARGUMENT_BYTES)
      Meter.refuse(
        `Too large total size of the arguments of scheduled functions from this mutation (limit: ${SCHEDULED_ARGUMENT_BYTES} bytes)`,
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
    if (this.ranges > INDEX_RANGES)
      Meter.refuse(
        `Too many reads in a single function execution (limit: ${INDEX_RANGES}). ${OVER_LIMIT_HELP}`,
      );
  }

  /**
   * A document's size as Convex measures it (convex-js `values/size.ts`), its `_id` at the size
   * of an id the deployment mints, since the deployment's id for the row is what it counts.
   */
  private static document(row: object): number {
    const value = Meter.convex(row);
    const id = value["_id"];
    const size = getConvexSize(value);
    return typeof id === "string" ? size - getConvexSize(id) - 4 + HOSTED_ID : size + HOSTED_ID;
  }

  private static refuse(message: string): never {
    throw new EmbeddedInadmissibleError("limitExceeded", { message });
  }

  // Every row the meter sees is a checked Convex document: the store's, or one a write staged.
  private static convex(row: object): Record<string, Value>;
  private static convex(row: object): unknown {
    return row;
  }
}
