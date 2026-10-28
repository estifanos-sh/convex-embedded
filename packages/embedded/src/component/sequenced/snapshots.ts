import type { Meter } from "../meter";
import type { Doc, Id, MutationCtx, QueryCtx } from "../server";
import { Capabilities } from "./capabilities";
import { Detached } from "./detached";
import type { Head } from "./fields";
import { Retention } from "./retention";
import type { Handles } from "./search";
import type { Install } from "../../../../../docs/spec/fields/feeds.yaml";

/**
 * The snapshot holds a device pages through ({@link Install}), each under its own capability:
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
      .withIndex("by_writer_and_field", (q) => q.eq("writer", writer).eq("field", doc.field))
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

  /**
   * Release as many of `writer`'s holds as `meter` leaves room for, a replica that will never
   * open or close one again, waking each field whose collection waits on them; whether more
   * remain.
   */
  static async release(
    this: void,
    ctx: MutationCtx,
    writer: string,
    meter: Meter,
    handles: Handles | undefined,
  ): Promise<boolean> {
    const room = await meter.room(Number.POSITIVE_INFINITY);
    const held = await ctx.db
      .query("snapshots")
      .withIndex("by_writer_and_field", (q) => q.eq("writer", writer))
      .take(room);
    const detached = new Detached(ctx, handles);
    await Promise.all(
      held.map(async (hold) => {
        await ctx.db.delete(hold._id);
        await detached.wake(hold.field);
      }),
    );
    await Retention.wake(
      ctx,
      held.map((hold) => hold.field),
    );
    return room > 0 && held.length === room;
  }
}
