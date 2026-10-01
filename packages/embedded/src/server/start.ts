import { record } from "../lib/record";
import type { Boundary } from "./query";

/**
 * A hosted cursor as a page hands it on. A page that starts at a device's boundary reads its
 * index range narrowed to that boundary, and Convex accepts a cursor only in the query that
 * minted it, so each cursor such a page mints carries the boundary with it: whichever page later
 * continues from the cursor, after a held page or alone, reads the same narrowed query.
 */
export class StartCursor {
  private static readonly PREFIX = "~";

  private constructor(
    readonly cursor: string,
    readonly boundary: Boundary | undefined,
  ) {}

  static encode(cursor: string, boundary: Boundary | undefined): string {
    if (boundary === undefined) return cursor;
    return `${StartCursor.PREFIX}${JSON.stringify({ c: cursor, b: boundary })}`;
  }

  /**
   * The cursor a hosted query reads from `text`, and the boundary its page started at. Text that
   * is not one of these is a plain cursor, which Convex judges itself.
   */
  static decode(text: string): StartCursor {
    const plain = new StartCursor(text, undefined);
    if (!text.startsWith(StartCursor.PREFIX)) return plain;
    let parsed: unknown;
    try {
      parsed = JSON.parse(text.slice(StartCursor.PREFIX.length));
    } catch {
      return plain;
    }
    const fields = record(parsed);
    const cursor = fields?.c;
    const boundary = record(fields?.b);
    if (
      typeof cursor !== "string" ||
      boundary === undefined ||
      typeof boundary.rowId !== "string" ||
      !Array.isArray(boundary.values) ||
      !boundary.values.every((entry) => typeof record(entry)?.field === "string")
    ) {
      return plain;
    }
    return new StartCursor(cursor, { rowId: boundary.rowId, values: boundary.values });
  }
}
