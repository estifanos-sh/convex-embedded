import type { PaginationOptions, PaginationResult } from "convex/server";

import { LIMITS } from "../lib/limits";
import { DocumentSize } from "../lib/size";
import type { Scanned } from "../../../../docs/spec/runtime/client.yaml";

/** {@link Scanned} */
const SOFT_PAGE_ROWS = 6_144;

/** {@link Scanned} */
export class Scan<Row extends object> {
  /** {@link Scanned} */
  cut = false;
  private readonly rows: Row[] = [];
  private bytes = 0;

  constructor(
    private readonly options: Pick<PaginationOptions, "maximumRowsRead" | "maximumBytesRead">,
    private readonly pinned: boolean,
  ) {}

  /** {@link Scanned} */
  get spent(): boolean {
    const { maximumRowsRead, maximumBytesRead } = this.options;
    this.cut ||=
      !this.pinned &&
      this.rows.length > 0 &&
      ((maximumRowsRead !== undefined && this.rows.length >= maximumRowsRead) ||
        (maximumBytesRead !== undefined && this.bytes >= maximumBytesRead));
    return this.cut;
  }

  /** {@link Scanned} */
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

  /** {@link Scanned} */
  drained(): void {
    const { maximumBytesRead } = this.options;
    this.cut ||=
      !this.pinned &&
      this.rows.length > 0 &&
      maximumBytesRead !== undefined &&
      this.bytes >= maximumBytesRead;
  }

  /** {@link Scanned} */
  read(row: Row, bytes: number = DocumentSize.value(row)): void {
    this.rows.push(row);
    this.bytes += bytes;
  }

  /** {@link Scanned} */
  get middle(): Row | undefined {
    return this.rows.length > 2 ? this.rows[Math.floor(this.rows.length / 2)] : undefined;
  }

  /** {@link Scanned} */
  status(returned: number): PaginationResult<unknown>["pageStatus"] {
    return Scan.status(this.options, this.cut, this.rows.length, this.bytes, returned);
  }

  /** {@link Scanned} */
  static status(
    options: Pick<PaginationOptions, "maximumRowsRead" | "maximumBytesRead">,
    cut: boolean,
    rows: number,
    bytes: number,
    returned: number,
  ): PaginationResult<unknown>["pageStatus"] {
    const { maximumRowsRead, maximumBytesRead } = options;
    const recommended =
      rows > (Math.min(maximumRowsRead ?? Infinity, LIMITS.documentsRead) * 3) / 4 ||
      bytes > (Math.min(maximumBytesRead ?? Infinity, LIMITS.bytesRead) * 3) / 4 ||
      returned > SOFT_PAGE_ROWS;
    return cut ? "SplitRequired" : recommended ? "SplitRecommended" : null;
  }
}
