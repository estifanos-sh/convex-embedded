import type { PaginationOptions, PaginationResult } from "convex/server";
import { getDocumentSize, type Value } from "convex/values";

import { Meter } from "./meter";

/** A page longer than this is recommended split: 3/4 of a Convex array's 8,192 items. */
const SOFT_PAGE_ROWS = 6_144;

/**
 * The rows one page read as Convex's `queryPage` counts them, on the device and the deployment
 * alike (convex-backend `crates/database/src/query/index_range.rs` `start_next` and
 * `split_cursor_position`, `crates/isolate/src/environment/udf/async_syscall.rs`
 * `read_page_from_query`; the `pageStatus` values are convex-js `src/server/pagination.ts`'s).
 * `maximumRowsRead` counts the rows the index yields before any filter, and `maximumBytesRead`
 * their bytes, each checked before the next row so a page reads at least one; the byte limit is
 * checked before the range is found exhausted and the row limit after, so a range that runs out
 * as its last row reaches the byte limit is cut and one that runs out at the row limit is done
 * (`index_range.rs` `start_next`). A page pinned at an end reads its whole range. A page cut by either ends after the last row it read and is
 * `"SplitRequired"`; one past three quarters of its limits, or of 8,192 rows, is
 * `"SplitRecommended"`; its split cursor stands after the middle row read, once it read more than
 * two.
 */
export class Scan<Row extends object> {
  /** Whether a limit ended the page. */
  cut = false;
  private readonly rows: Row[] = [];
  private bytes = 0;

  constructor(
    private readonly options: Pick<PaginationOptions, "maximumRowsRead" | "maximumBytesRead">,
    private readonly pinned: boolean,
  ) {}

  /** Whether the page stops before reading another row; once it does, `cut` holds. */
  get spent(): boolean {
    const { maximumRowsRead, maximumBytesRead } = this.options;
    this.cut ||=
      !this.pinned &&
      this.rows.length > 0 &&
      ((maximumRowsRead !== undefined && this.rows.length >= maximumRowsRead) ||
        (maximumBytesRead !== undefined && this.bytes >= maximumBytesRead));
    return this.cut;
  }

  /**
   * The refusal of limits Convex refuses, `queryPage`'s own text, or `undefined`: each must be a
   * positive integer (`async_syscall.rs` `query_page` reads them as `usize` and refuses zero).
   */
  static refusal(
    options: Pick<PaginationOptions, "maximumRowsRead" | "maximumBytesRead">,
  ): string | undefined {
    const { maximumRowsRead, maximumBytesRead } = options;
    return [maximumRowsRead, maximumBytesRead].every(
      (limit) => limit === undefined || (Number.isSafeInteger(limit) && limit > 0),
    )
      ? undefined
      : "maximumRowsRead and maximumBytesRead must be greater than 0";
  }

  /** Marks the range run out: cut when the rows read already reach the byte limit. */
  drained(): void {
    const { maximumBytesRead } = this.options;
    this.cut ||=
      !this.pinned &&
      this.rows.length > 0 &&
      maximumBytesRead !== undefined &&
      this.bytes >= maximumBytesRead;
  }

  /** The last row read, which a cut page's cursor stands after. */
  get last(): Row | undefined {
    return this.rows.at(-1);
  }

  /** Counts `row`, read from the index before any filter. */
  read(row: Row): void {
    this.rows.push(row);
    this.bytes += getDocumentSize(document(row));
  }

  /** The page's split metadata, the split cursor spelled by `cursor` from the row it stands after. */
  split(
    returned: number,
    cursor: (row: Row) => string,
  ): Pick<PaginationResult<unknown>, "splitCursor" | "pageStatus"> {
    const { middle } = this;
    return {
      splitCursor: middle === undefined ? null : cursor(middle),
      pageStatus: this.status(returned),
    };
  }

  /** The row a page splits after, once it read more than two. */
  get middle(): Row | undefined {
    return this.rows.length > 2 ? this.rows[Math.floor(this.rows.length / 2)] : undefined;
  }

  /** The page's status, having handed on `returned` rows. */
  status(returned: number): PaginationResult<unknown>["pageStatus"] {
    return Scan.status(this.options, this.cut, this.rows.length, this.bytes, returned);
  }

  /** A page's status: cut by a limit, past three quarters of one, or neither. */
  static status(
    options: Pick<PaginationOptions, "maximumRowsRead" | "maximumBytesRead">,
    cut: boolean,
    rows: number,
    bytes: number,
    returned: number,
  ): PaginationResult<unknown>["pageStatus"] {
    const { maximumRowsRead, maximumBytesRead } = options;
    const recommended =
      rows > (Math.min(maximumRowsRead ?? Infinity, Meter.ROWS) * 3) / 4 ||
      bytes > (Math.min(maximumBytesRead ?? Infinity, Meter.BYTES) * 3) / 4 ||
      returned > SOFT_PAGE_ROWS;
    return cut ? "SplitRequired" : recommended ? "SplitRecommended" : null;
  }
}

// A row a page reads is a Convex document, as the store and the deployment hold it: the one place
// a scanned row is typed as one.
function document(row: object): Record<string, Value>;
function document(row: object): unknown {
  return row;
}
