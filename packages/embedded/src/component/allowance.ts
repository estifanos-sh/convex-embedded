/** The most one Convex document can hold (https://docs.convex.dev/production/state/limits). */
const DOCUMENT_BYTES = 1024 * 1024;

/** Documents one step past a check reads or writes at most: a hit's holder, cluster and flag. */
const STEP_DOCUMENTS = 4;

/** What one transaction may read and write. */
export interface Limits {
  readonly ranges: number;
  readonly documents: number;
  readonly read: number;
  readonly written: number;
}

/**
 * What one transaction may still read and write, kept under Convex's limits: 4,096 index ranges,
 * 32,000 documents scanned, 16 MiB read and 16 MiB written. A component cannot bound a read by
 * bytes (`paginate`, the one read that takes `maximumBytesRead`, is refused outside the app as
 * `PaginationUnsupportedInComponents`), so each read takes only as many documents as fit what is
 * left were each as large as a document may be, and then counts what it read. A document whose
 * fields hold application keys may hold a mebibyte, so the bound holds whatever they hold.
 */
export class Allowance {
  #ranges = 0;
  #documents = 0;
  #read = 0;
  #written = 0;

  constructor(
    private readonly limits: Limits = {
      ranges: 3_000,
      documents: 16_000,
      read: 12 * DOCUMENT_BYTES,
      written: 12 * DOCUMENT_BYTES,
    },
  ) {}

  /** How many documents the next range may take, up to `want`; 0 once the allowance is spent. */
  room(want: number): number {
    if (this.#ranges >= this.limits.ranges) return 0;
    return Math.max(
      0,
      Math.min(
        want,
        this.limits.documents - this.#documents,
        Math.floor((this.limits.read - this.#read) / DOCUMENT_BYTES),
        Math.floor((this.limits.written - this.#written) / DOCUMENT_BYTES),
      ),
    );
  }

  /** Whether a step that reads and writes a few whole documents may no longer start. */
  get spent(): boolean {
    return this.room(STEP_DOCUMENTS) < STEP_DOCUMENTS;
  }

  /** Counts one index range or get and the documents it read. */
  read(documents: readonly object[]): void {
    this.#ranges += 1;
    this.#documents += documents.length;
    for (const document of documents) this.#read += Allowance.size(document);
  }

  /**
   * Counts a document written: inserted, replaced, patched to, or deleted; one not read counts
   * as large as a document may be.
   */
  wrote(document?: object): void {
    this.#written += document === undefined ? DOCUMENT_BYTES : Allowance.size(document);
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
