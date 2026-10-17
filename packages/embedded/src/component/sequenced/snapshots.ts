import type { Doc, Id, MutationCtx, QueryCtx } from "../server";
import { Capabilities } from "./capabilities";
import type { Head } from "./fields";

/**
 * The snapshot holds a device pages through (docs/laws/pages.md), each under its own capability:
 * one a replica and field, so a replica's open replaces the hold its earlier open of the field
 * left, and a retried or abandoned open pins nothing past the replica's next.
 */
export class Snapshots {
  constructor(private readonly db: QueryCtx["db"]) {}

  /** The hold `hold` names, once its caller shows the capability `open` answered for it. */
  async held(args: {
    readonly hold: string;
    readonly identity?: string | undefined;
    readonly cap?: string | undefined;
  }): Promise<Doc<"snapshots"> | null> {
    const id = this.db.normalizeId("snapshots", args.hold);
    const hold = id === null ? null : await this.db.get(id);
    if (hold !== null)
      (await Capabilities.open(this.db)).check(args.identity, hold.field, hold.seq, args.cap);
    return hold;
  }

  /**
   * Hold `doc`'s head for `writer`, in place of the hold its earlier open of the field left. It
   * writes only the hold, never the head row, so the opens of many replicas meet nothing.
   */
  static async open(
    this: void,
    db: MutationCtx["db"],
    doc: Head,
    writer: string,
  ): Promise<Id<"snapshots">> {
    const earlier = await db
      .query("snapshots")
      .withIndex("by_field_and_writer", (q) => q.eq("field", doc.field).eq("writer", writer))
      .unique();
    if (earlier !== null) await db.delete(earlier._id);
    return await db.insert("snapshots", {
      field: doc.field,
      writer,
      seq: doc.seq,
      ...(doc.roots === undefined ? {} : { roots: doc.roots }),
      ...(doc.tops === undefined ? {} : { tops: doc.tops }),
      count: doc.count,
    });
  }
}
