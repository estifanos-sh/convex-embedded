import { Writer } from "../../sequence/id";
import type { Doc, MutationCtx, QueryCtx } from "../server";
import { Bytes } from "./bytes";
import type { Bound } from "../../../../../docs/spec/mutations/admission.yaml";

/**
 * The writers a replica's root pushed as ({@link Bound}): each filed under the root its first
 * admitted push named, beside the one it succeeded, never changed after.
 */
export class Ancestry {
  readonly #filed = new Map<string, Promise<Doc<"ancestry"> | null>>();

  constructor(private readonly db: QueryCtx["db"]) {}

  /** The row `hex` is filed under, read once an `Ancestry`. */
  filed(hex: string): Promise<Doc<"ancestry"> | null> {
    const held =
      this.#filed.get(hex) ??
      this.db
        .query("ancestry")
        .withIndex("by_hex", (q) => q.eq("hex", hex))
        .unique();
    this.#filed.set(hex, held);
    return held;
  }

  /**
   * File `writer` under `root` on its first admitted push, beside the writer the root last pushed
   * as, which it succeeds.
   */
  static async file(
    this: void,
    db: MutationCtx["db"],
    root: string,
    writer: Writer,
  ): Promise<void> {
    const held = await db
      .query("ancestry")
      .withIndex("by_hex", (q) => q.eq("hex", writer.hex))
      .unique();
    if (held !== null) return;
    const last = await db
      .query("ancestry")
      .withIndex("by_root", (q) => q.eq("root", root))
      .order("desc")
      .first();
    await db.insert("ancestry", {
      root,
      writer: Bytes.buffer(writer.bytes),
      hex: writer.hex,
      ...(last === null ? {} : { prior: last.writer }),
    });
  }
}
