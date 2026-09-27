import type { Doc } from "./server";
import { hostedError } from "../lib/error";

type Revision = Doc<"revisions">;

/** A position in a row's revisions, newest first: its creation time, then Convex's own order. */
export class RevisionCursor {
  constructor(
    readonly createdAt: number,
    readonly creationTime: number,
    readonly id: string,
  ) {}

  static of(row: Revision): RevisionCursor {
    return new RevisionCursor(row.createdAt, row._creationTime, row._id);
  }

  static decode(cursor: string | null): RevisionCursor | undefined {
    if (cursor === null || cursor === "") return undefined;
    const parsed: unknown = JSON.parse(cursor);
    if (!Array.isArray(parsed) || parsed.length !== 3)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "Invalid revision cursor.");
    const [createdAt, creationTime, id]: unknown[] = parsed;
    if (typeof createdAt !== "number" || typeof creationTime !== "number" || typeof id !== "string")
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "Invalid revision cursor.");
    return new RevisionCursor(createdAt, creationTime, id);
  }

  encode(): string {
    return JSON.stringify([this.createdAt, this.creationTime, this.id]);
  }

  /** Whether `row` comes after this position, newest first. */
  before(row: Revision): boolean {
    if (row.createdAt !== this.createdAt) return row.createdAt < this.createdAt;
    if (row._creationTime !== this.creationTime) return row._creationTime < this.creationTime;
    return row._id < this.id;
  }
}
