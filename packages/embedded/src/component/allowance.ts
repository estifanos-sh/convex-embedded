import type { QueryMeta } from "convex/server";

/** The most one Convex document can hold (https://docs.convex.dev/production/state/limits). */
const DOCUMENT_BYTES = 1024 * 1024;

/**
 * What a check keeps back for the step it admits and the writes and schedules after it: a few
 * whole documents read and written, and the ranges and documents they cost.
 */
const RESERVE = { ranges: 64, documents: 256, bytes: 4 * DOCUMENT_BYTES };

/**
 * What one transaction may still read and write, as Convex itself counts it
 * (`ctx.meta.getTransactionMetrics`), kept under its limits: index ranges, documents scanned,
 * bytes read, and documents and bytes written. A component cannot bound a read by bytes
 * (`paginate`, the one read that takes `maximumBytesRead`, is refused outside the app as
 * `PaginationUnsupportedInComponents`), so a range takes only as many documents as fit what is
 * left were each as large as a document may be. A document whose fields hold application keys
 * may hold a mebibyte, so the bound holds whatever they hold.
 */
export class Allowance {
  constructor(private readonly ctx: { meta: QueryMeta }) {}

  /** How many documents the next range may take, up to `want`; 0 once the allowance is spent. */
  async room(want: number): Promise<number> {
    const metrics = await this.ctx.meta.getTransactionMetrics();
    const bytes = (remaining: number) => Math.floor((remaining - RESERVE.bytes) / DOCUMENT_BYTES);
    return Math.max(
      0,
      Math.min(
        want,
        metrics.databaseQueries.remaining > RESERVE.ranges ? Number.POSITIVE_INFINITY : 0,
        metrics.documentsRead.remaining - RESERVE.documents,
        metrics.documentsWritten.remaining - RESERVE.documents,
        bytes(metrics.bytesRead.remaining),
        bytes(metrics.bytesWritten.remaining),
      ),
    );
  }

  /** The bytes the transaction has read so far. */
  async read(): Promise<number> {
    return (await this.ctx.meta.getTransactionMetrics()).bytesRead.used;
  }

  /** Whether a step that reads and writes a few whole documents may no longer start. */
  async spent(): Promise<boolean> {
    return (await this.room(1)) === 0;
  }

  /**
   * Bytes a value encodes to, from above: UTF-8 for strings, its length for bytes, and a margin
   * for every value, key and container.
   */
  static size(value: unknown): number {
    if (typeof value === "string") return 8 + Allowance.#utf8(value);
    if (value instanceof ArrayBuffer) return 8 + value.byteLength;
    if (Array.isArray(value))
      return value.reduce<number>((total, item) => total + Allowance.size(item), 8);
    if (typeof value === "object" && value !== null) {
      let total = 8;
      for (const [key, item] of Object.entries(value))
        total += Allowance.#utf8(key) + Allowance.size(item);
      return total;
    }
    return 16;
  }

  static #utf8(text: string): number {
    let bytes = 0;
    for (let index = 0; index < text.length; index += 1) {
      const unit = text.charCodeAt(index);
      bytes += unit < 0x80 ? 1 : unit < 0x800 ? 2 : 3;
    }
    return bytes;
  }
}
