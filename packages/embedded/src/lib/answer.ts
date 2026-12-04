import type { PaginationOptions, PaginationResult } from "convex/server";

import { Scan } from "../client/scan";
import { LIMITS } from "./limits";
import { Cursor, type CursorEntry } from "./cursor";
import { EmbeddedInvalidArgumentError } from "./error";
import { Hasher, Hex } from "./digest";
import { Domain } from "./domain";

/** One page a read walked: its rows, whether its range ran out, where it ends and splits. */
export interface Walk<Row> {
  readonly page: Row[];
  readonly exhausted: boolean;
  /** Where a page that did not run out continues: past its last row, or the last a limit cut. */
  readonly last?: readonly CursorEntry[] | undefined;
  readonly middle?: readonly CursorEntry[] | undefined;
  readonly status: PaginationResult<unknown>["pageStatus"];
}

/** What a watch's journal holds of a paginated read: where its end and its chained starts pinned. */
export interface Journal {
  pinned?(key: string): string | undefined;
  anchor?(pin: string): string | undefined;
}

/**
 * One paginated read as Convex's `paginate` answers it (convex-js `query_impl.ts` `paginate`,
 * convex-backend `async_syscall.rs` `query_page`), on the device and the deployment alike: its
 * options checked with Convex's text, its cursors read for its scope, and the page a read walked
 * answered as `page`, `isDone`, `continueCursor`, `splitCursor` and `pageStatus`. A page with an
 * end (the caller's `endCursor`, or the one its watch pinned) runs to it and answers it; a done
 * page answers the end of the range, provisional until its watch pins it (`pin`), and a page
 * chained from that provisional end starts where it pinned.
 */
export class Answer {
  private constructor(
    readonly scope: string,
    /** The read's range and start cursor, which a watch pins its end under. */
    readonly key: string,
    readonly start: Cursor | undefined,
    readonly end: Cursor | undefined,
    private readonly endCursor: string | null,
  ) {}

  static open(options: PaginationOptions, scope: string, journal?: Journal): Answer {
    Answer.check(options);
    const cursor = Cursor.read(options.cursor, scope);
    const anchor = cursor?.pin === undefined ? undefined : journal?.anchor?.(cursor.pin);
    const start = anchor === undefined ? cursor : Cursor.read(anchor, scope);
    const key = `${scope}\0${options.cursor ?? ""}`;
    const endCursor = options.endCursor ?? journal?.pinned?.(key) ?? null;
    return new Answer(scope, key, start, Cursor.read(endCursor, scope), endCursor);
  }

  /** Convex's refusals of a page's options, in its order and with its text. */
  static check(options: PaginationOptions): void {
    const { numItems }: { numItems: unknown } = options;
    if (typeof numItems !== "number" || numItems < 0)
      throw new EmbeddedInvalidArgumentError(
        `\`options.numItems\` must be a positive number. Received \`${String(numItems)}\`.`,
        true,
      );
    if (!Number.isFinite(numItems))
      throw new EmbeddedInvalidArgumentError(
        "Invalid arguments for `queryPage`: invalid type: null, expected usize",
        true,
      );
    if (!Number.isInteger(numItems))
      throw new EmbeddedInvalidArgumentError(
        `Invalid arguments for \`queryPage\`: invalid type: floating point \`${numItems}\`, expected usize`,
        true,
      );
    if (numItems === 0)
      throw new EmbeddedInvalidArgumentError(
        "Must request at least 1 document while paginating",
        true,
      );
    if (numItems > LIMITS.documentsRead)
      throw new EmbeddedInvalidArgumentError(`Requested too many items: ${numItems}`, true);
    const refusal = Scan.refusal(options);
    if (refusal !== undefined) throw new EmbeddedInvalidArgumentError(refusal, true);
  }

  /** The name a paginated read's end is pinned under, wherever a cursor names it. */
  static pin(key: string): string {
    return Hex.encode(new Hasher(Domain.QUERY_KEY).text(key).finish());
  }

  /** The end of the done page `key` of a read of `scope` reads, wherever that page first pins. */
  static provisional(scope: string, key: string): string {
    return Cursor.end(scope, Answer.pin(key)).encode();
  }

  /** Whether the page runs to a fixed end. */
  get pinned(): boolean {
    return this.end !== undefined;
  }

  /** The answer of a page that starts at the end of its range, which reads nothing. */
  get exhausted(): PaginationResult<never> | undefined {
    if (this.start?.end !== true) return undefined;
    return {
      page: [],
      isDone: true,
      continueCursor: this.endCursor ?? Answer.provisional(this.scope, this.key),
      splitCursor: null,
      pageStatus: null,
    };
  }

  /** The answer of the page `walk` read. */
  page<Row>(walk: Walk<Row>): PaginationResult<Row> {
    const { exhausted, last, middle } = walk;
    const continueCursor =
      this.endCursor ??
      (exhausted || last === undefined
        ? Answer.provisional(this.scope, this.key)
        : Cursor.at(this.scope, last).encode());
    return {
      page: walk.page,
      isDone: this.end === undefined ? exhausted : this.end.end && exhausted,
      continueCursor,
      splitCursor: middle === undefined ? null : Cursor.at(this.scope, middle).encode(),
      pageStatus: walk.status,
    };
  }
}
