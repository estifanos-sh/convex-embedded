import type { Doc } from "./server";
import { hostedError } from "../lib/error";

type Revision = Doc<"revisions">;

/**
 * A position in a row's revisions, newest first: its creation time, then its `revId`, which every
 * replica holding the revision shares, so a page resumes past a run of equal times by index. The
 * end of the range is a cursor of its own, which a done page answers, as Convex's does: a page
 * pinned at it reads the whole range past its start.
 */
export class RevisionCursor {
  static readonly END = "[]";

  private constructor(readonly position: { createdAt: number; revId: string } | undefined) {}

  get end(): boolean {
    return this.position === undefined;
  }

  static of(row: Revision): RevisionCursor {
    return new RevisionCursor({ createdAt: row.createdAt, revId: row.revId });
  }

  /** The cursor a request carries; one that is not a revision cursor is refused, as the runtime's. */
  static decode(cursor: string | null): RevisionCursor | undefined {
    if (cursor === null) return undefined;
    const parsed = RevisionCursor.#parse(cursor);
    if (Array.isArray(parsed) && parsed.length === 0) return new RevisionCursor(undefined);
    if (Array.isArray(parsed) && parsed.length === 2) {
      const [createdAt, revId]: unknown[] = parsed;
      if (typeof createdAt === "number" && typeof revId === "string")
        return new RevisionCursor({ createdAt, revId });
    }
    throw hostedError("EMBEDDED_INVALID_ARGUMENT", `invalid pagination cursor: ${cursor}`);
  }

  static #parse(cursor: string): unknown {
    try {
      return JSON.parse(cursor);
    } catch {
      return undefined;
    }
  }

  encode(): string {
    return this.position === undefined
      ? RevisionCursor.END
      : JSON.stringify([this.position.createdAt, this.position.revId]);
  }

  /** Whether `row` comes after this position, newest first; nothing comes after the end. */
  before(row: Revision): boolean {
    if (this.position === undefined) return false;
    if (row.createdAt !== this.position.createdAt) return row.createdAt < this.position.createdAt;
    return row.revId < this.position.revId;
  }
}
