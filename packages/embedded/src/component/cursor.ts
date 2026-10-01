import type { Doc } from "./server";
import { hostedError } from "../lib/error";

type Revision = Doc<"revisions">;

/**
 * A position in a row's revisions, newest first: its creation time, then its `revId`, which every
 * replica holding the revision shares, so a page resumes past a run of equal times by index.
 */
export class RevisionCursor {
  constructor(
    readonly createdAt: number,
    readonly revId: string,
  ) {}

  static of(row: Revision): RevisionCursor {
    return new RevisionCursor(row.createdAt, row.revId);
  }

  static decode(cursor: string | null): RevisionCursor | undefined {
    if (cursor === null || cursor === "") return undefined;
    const parsed: unknown = JSON.parse(cursor);
    if (!Array.isArray(parsed) || parsed.length !== 2)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "Invalid revision cursor.");
    const [createdAt, revId]: unknown[] = parsed;
    if (typeof createdAt !== "number" || typeof revId !== "string")
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "Invalid revision cursor.");
    return new RevisionCursor(createdAt, revId);
  }

  encode(): string {
    return JSON.stringify([this.createdAt, this.revId]);
  }

  /** Whether `row` comes after this position, newest first. */
  before(row: Revision): boolean {
    if (row.createdAt !== this.createdAt) return row.createdAt < this.createdAt;
    return row.revId < this.revId;
  }
}
