import type { Doc } from "./server";
import { hostedError } from "../lib/error";

type Revision = Doc<"revisions">;

/** The row a page of revisions reads, as every replica names it: its table and lineage id. */
export type RevisionRow = { table: string; lineage: string };

/**
 * A position in one row's revisions, newest first: its creation time, then its `revId`, which every
 * replica holding the revision shares, so a page resumes past a run of equal times by index. The
 * end of the range is a cursor of its own, which a done page answers, as Convex's does: a page
 * pinned at it reads the whole range past its start. Every cursor names its row by lineage id,
 * the same on the device and the deployment, so a device's cursor resumes the deployment's run of
 * the same page, and a cursor of another row is refused whether or not its revision still exists.
 */
export class RevisionCursor {
  private constructor(
    private readonly row: RevisionRow,
    readonly position: { createdAt: number; revId: string } | undefined,
  ) {}

  get end(): boolean {
    return this.position === undefined;
  }

  static end(row: RevisionRow): RevisionCursor {
    return new RevisionCursor(row, undefined);
  }

  static of(row: RevisionRow, revision: Revision): RevisionCursor {
    return new RevisionCursor(row, { createdAt: revision.createdAt, revId: revision.revId });
  }

  /**
   * The cursor a request for `row`'s revisions carries: one that is not a revision cursor is
   * refused as the runtime refuses one, and one of another row as Convex refuses a cursor of
   * another query.
   */
  static decode(row: RevisionRow, cursor: string | null): RevisionCursor | undefined {
    if (cursor === null) return undefined;
    const parsed = RevisionCursor.#parse(cursor);
    if (!Array.isArray(parsed) || (parsed.length !== 2 && parsed.length !== 4))
      throw RevisionCursor.#invalid(cursor);
    const [table, lineage, createdAt, revId]: unknown[] = parsed;
    if (typeof table !== "string" || typeof lineage !== "string")
      throw RevisionCursor.#invalid(cursor);
    if (table !== row.table || lineage !== row.lineage)
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "Tried to run a query starting from a cursor, but it looks like this cursor is from a different query.",
      );
    if (parsed.length === 2) return new RevisionCursor(row, undefined);
    if (typeof createdAt !== "number" || typeof revId !== "string")
      throw RevisionCursor.#invalid(cursor);
    return new RevisionCursor(row, { createdAt, revId });
  }

  static #parse(cursor: string): unknown {
    try {
      return JSON.parse(cursor);
    } catch {
      return undefined;
    }
  }

  static #invalid(cursor: string) {
    return hostedError("EMBEDDED_INVALID_ARGUMENT", `invalid pagination cursor: ${cursor}`);
  }

  encode(): string {
    const { table, lineage } = this.row;
    return JSON.stringify(
      this.position === undefined
        ? [table, lineage]
        : [table, lineage, this.position.createdAt, this.position.revId],
    );
  }

  /** Whether `revision` comes after this position, newest first; nothing comes after the end. */
  before(revision: Revision): boolean {
    if (this.position === undefined) return false;
    if (revision.createdAt !== this.position.createdAt)
      return revision.createdAt < this.position.createdAt;
    return revision.revId < this.position.revId;
  }
}
