import type { PaginationOptions, PaginationResult } from "convex/server";

import { Scan } from "../client/scan";
import { LIMITS } from "./limits";
import { Cursor, type CursorEntry } from "./cursor";
import { EmbeddedInvalidArgumentError } from "./error";
import { Hasher, Hex } from "./digest";
import { Domain } from "./domain";
import type { Answered, Pin, Provisional } from "../../../../docs/spec/queries/pagination.yaml";

/** {@link Answered} */
export interface Walk<Row> {
  readonly page: Row[];
  readonly exhausted: boolean;
  /** {@link Answered} */
  readonly last?: readonly CursorEntry[] | undefined;
  readonly middle?: readonly CursorEntry[] | undefined;
  readonly status: PaginationResult<unknown>["pageStatus"];
}

/** {@link Pin} */
export interface Journal {
  pinned?(key: string): string | undefined;
  anchor?(pin: string): string | undefined;
}

/** {@link Answered} */
export class Answer {
  private constructor(
    readonly scope: string,
    /** {@link Pin} */
    readonly key: string,
    readonly start: Cursor | undefined,
    readonly end: Cursor | undefined,
    private readonly endCursor: string | null,
  ) {}

  static open(
    options: PaginationOptions,
    scopes: readonly [string, string?],
    journal?: Journal,
  ): Answer {
    const [scope] = scopes;
    Answer.check(options);
    const cursor = Cursor.read(options.cursor, scopes);
    const anchor = cursor?.pin === undefined ? undefined : journal?.anchor?.(cursor.pin);
    const start = anchor === undefined ? cursor : Cursor.read(anchor, scopes);
    const key = `${scope}\0${options.cursor ?? ""}`;
    const endCursor = options.endCursor ?? journal?.pinned?.(key) ?? null;
    return new Answer(scope, key, start, Cursor.read(endCursor, scopes), endCursor);
  }

  /** {@link Answered} */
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

  /** {@link Pin} */
  static pin(key: string): string {
    return Hex.encode(new Hasher(Domain.QUERY_KEY).text(key).finish());
  }

  /** {@link Provisional} */
  static provisional(scope: string, key: string): string {
    return Cursor.end(scope, Answer.pin(key)).encode();
  }

  /** {@link Pin} */
  get pinned(): boolean {
    return this.end !== undefined;
  }

  /** {@link Answered} */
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

  /** {@link Answered} */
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
