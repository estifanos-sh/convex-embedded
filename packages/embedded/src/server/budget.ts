import { Meter, WARNING } from "../component/meter";
import { Log } from "../component/sequenced/log";
import { Seal } from "../lib/digest";
import type { Usage } from "../lib/limit";
import { LIMITS } from "../lib/limits";
import { DocumentSize } from "../lib/size";
import type { Grown } from "../../../../docs/spec/queries/pagination.yaml";
import type { Tail, Walked } from "../../../../docs/spec/fields/feeds.yaml";

/** {@link Grown}: what a page's walk may still read of its transaction and return in its answer. */
export class Budget {
  static readonly LINE = Math.floor(WARNING * LIMITS.functionResultBytes);
  /** {@link Tail}, {@link Walked}: what a walk naming `follows` leaves its tails to read and return. */
  static readonly TAILS: Partial<Usage> = Meter.plus(Meter.CALL, {
    documentsRead: Log.PAGE.documents + Log.FIELD.documents,
    databaseQueries: Log.PAGE.ranges + Log.FIELD.ranges,
    bytesRead: Log.PAGE.bytes + LIMITS.documentBytes,
  });
  static readonly TAILED = Log.PAGE.bytes + LIMITS.documentBytes;

  #bytes = 0;
  #rows = 0;
  #returned = 0;
  #costliest = 0;
  #heaviest = 0;

  private constructor(
    private readonly bytesRead: number,
    private readonly documentsRead: number,
    private readonly room: number,
    private readonly capped: number,
  ) {}

  static async open(
    meter: Meter,
    room: number | undefined,
    fields: readonly string[],
    tails = false,
  ): Promise<Budget> {
    const { bytesRead, documentsRead } = await meter.residual(tails ? Budget.TAILS : {});
    let capped = DocumentSize.value(fields);
    for (const field of fields)
      capped += DocumentSize.value({ field, cap: "0".repeat(2 * Seal.BYTES), upTo: 0n });
    const line = room ?? Number.POSITIVE_INFINITY;
    return new Budget(bytesRead, documentsRead, tails ? line - Budget.TAILED : line, capped);
  }

  /** What the walk predicts its rows return. */
  get returned(): number {
    return this.#returned;
  }

  read(bytes: number): void {
    this.#bytes += bytes;
    this.#rows += 1;
    this.#costliest = Math.max(this.#costliest, bytes);
  }

  take(table: string, rowId: string, bytes: number): void {
    const returned = bytes + 2 * DocumentSize.value({ table, rowId }) + 8 + 1 + this.capped;
    this.#returned += returned;
    this.#heaviest = Math.max(this.#heaviest, returned);
  }

  get spent(): boolean {
    return (
      this.#bytes + this.#costliest > this.bytesRead ||
      this.#rows + 1 > this.documentsRead ||
      this.#returned + this.#heaviest > this.room
    );
  }
}
