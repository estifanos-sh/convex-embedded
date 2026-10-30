import { v } from "convex/values";

import type { Meter } from "../meter";
import type { Doc, Id, MutationCtx, QueryCtx } from "../server";
import { Capabilities, capabilityValidator } from "./capabilities";
import { Detached } from "./detached";
import type { Head } from "./fields";
import { runValidator } from "./held";
import { namedValidator } from "./lineage";
import { placeValidator } from "./rendered";
import { Retention } from "./retention";
import type { Handles } from "./search";
import type { Install } from "../../../../../docs/spec/fields/feeds.yaml";

export const snapshotPageValidator = v.object({
  pages: v.array(v.bytes()),
  next: v.bytes(),
  done: v.boolean(),
});

/** {@link Install} */
export const shownValidator = v.object({
  seq: v.number(),
  root: v.bytes(),
  tops: v.bytes(),
  count: v.number(),
  held: v.array(runValidator),
  capability: capabilityValidator,
  page: snapshotPageValidator,
  named: v.array(namedValidator),
});

export const placedValidator = v.object({
  ...shownValidator.fields,
  place: v.optional(placeValidator),
});

/** A version of a field's head a snapshot reads: a hold's fields, written or not. */
export type Version = Omit<Doc<"snapshots">, "_id" | "_creationTime">;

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

  static async unheld(
    this: void,
    db: QueryCtx["db"],
    writer: string,
    field: string,
  ): Promise<boolean> {
    const [pinned, holding] = await Promise.all([
      db
        .query("pins")
        .withIndex("by_writer_and_field", (q) => q.eq("writer", writer).eq("field", field))
        .first(),
      db
        .query("snapshots")
        .withIndex("by_writer_and_field", (q) => q.eq("writer", writer).eq("field", field))
        .first(),
    ]);
    return pinned === null && holding === null;
  }

  /** The version of `doc`'s head a snapshot of it for `writer` reads, held or not. */
  static version(this: void, doc: Head, writer: string): Version {
    return {
      field: doc.field,
      writer,
      seq: doc.seq,
      ...(doc.roots === undefined ? {} : { roots: doc.roots }),
      ...(doc.tops === undefined ? {} : { tops: doc.tops }),
      count: doc.count,
    };
  }

  /**
   * Holds `version` for its writer while its snapshot has pages left to read (`more`), in place of
   * the hold its earlier open of the field left; a snapshot its open answered whole holds nothing
   * ({@link Install}). It writes only holds, never the head row, so the opens of many replicas meet
   * nothing. Answers the hold, if one is taken, and whether an earlier hold went with none in its
   * place, which moves what collection waits on.
   */
  static async open(
    this: void,
    db: MutationCtx["db"],
    version: Version,
    more: boolean,
  ): Promise<{ hold: Id<"snapshots"> | undefined; released: boolean }> {
    const earlier = await db
      .query("snapshots")
      .withIndex("by_writer_and_field", (q) =>
        q.eq("writer", version.writer).eq("field", version.field),
      )
      .unique();
    if (earlier !== null) await db.delete(earlier._id);
    if (!more) return { hold: undefined, released: earlier !== null };
    return { hold: await db.insert("snapshots", version), released: false };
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
