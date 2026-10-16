import type { Doc, Id, MutationCtx, QueryCtx } from "../server";
import { Capabilities } from "./capabilities";
import type { Head } from "./fields";

/**
 * The snapshot holds a device pages through (protocol §3.4), each under its own capability: one a
 * replica and field, so a replica's open replaces the hold its earlier open of the field left, and
 * a retried or abandoned open pins nothing past the replica's next.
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
   * Hold `doc`'s head for `writer`, in place of the hold its earlier open of the field left; the
   * head row's count of holds and lowest pinned seq follow.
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
    const hold = await db.insert("snapshots", {
      field: doc.field,
      writer,
      seq: doc.seq,
      ...(doc.roots === undefined ? {} : { roots: doc.roots }),
      ...(doc.tops === undefined ? {} : { tops: doc.tops }),
      count: doc.count,
    });
    await db.patch(doc._id, {
      holds: doc.holds + (earlier === null ? 1 : 0),
      pinned: await Snapshots.#pinned(db, doc.field),
    });
    return hold;
  }

  /** Release `hold`; answers the holds its field has left. */
  static async close(
    this: void,
    db: MutationCtx["db"],
    doc: Head,
    hold: Doc<"snapshots">,
  ): Promise<number> {
    await db.delete(hold._id);
    const holds = doc.holds - 1;
    await db.patch(doc._id, { holds, pinned: await Snapshots.#pinned(db, doc.field) });
    return holds;
  }

  /** The lowest seq a hold of `field` pins, if any does. */
  static async #pinned(this: void, db: QueryCtx["db"], field: string): Promise<number | undefined> {
    const lowest = await db
      .query("snapshots")
      .withIndex("by_field_and_seq", (q) => q.eq("field", field))
      .first();
    return lowest?.seq;
  }
}
