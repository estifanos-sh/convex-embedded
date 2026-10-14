import { type Infer, v } from "convex/values";

import { Meter } from "../meter";
import type { MutationCtx, QueryCtx } from "../server";
import { Capabilities, capabilityValidator } from "./capabilities";
import { Placements } from "./placements";

/**
 * One field's pin as a replica's push carries it: the seq every record its device may still push
 * of the field stands at or above, with the capability a page or feed handed the device for it,
 * which a first pin shows; no seq releases it.
 */
export const pinValidator = v.object({
  field: v.string(),
  seq: v.optional(v.number()),
  capability: v.optional(capabilityValidator),
});
export type Pin = Infer<typeof pinValidator>;

/**
 * Each replica's pin of each field its device holds (`pins`, protocol §6 "Pins"): the lowest base
 * among the device's unresolved records of the field, or the seq it holds the field at when it has
 * none. A field's floor never passes the lowest live pin, so a record still on a device, offline or
 * behind a slow push, stands on a base the field keeps. A pin moves only up, by its replica's own
 * pushes, and leaves only when its replica releases it or a push of its writer is reclaimed: never
 * by time. Only the replica's pushes write its rows, and a sequencer batch reads them only below
 * where its floor would move, so a push meets no batch.
 */
export class Pins {
  constructor(private readonly db: QueryCtx["db"]) {}

  /** The lowest pin of `field` below `below`, which only a replica that far behind holds. */
  async lowest(field: string, below: number): Promise<number | undefined> {
    const pin = await this.db
      .query("pins")
      .withIndex("by_field_and_seq", (q) => q.eq("field", field).lt("seq", below))
      .first();
    return pin?.seq;
  }

  /**
   * Apply `writer`'s carried pins in order, as many as the transaction holds room for past a
   * step's reserve; answers how many it took. A pin raises the writer's own, releases it, or, for
   * a field the writer holds no pin of, starts one once its capability is this deployment's for
   * `identity`: a replica pins only a field a page disclosed to it. One the capability does not
   * prove is taken and pins nothing.
   */
  static async apply(
    this: void,
    ctx: MutationCtx,
    secret: Uint8Array | undefined,
    writer: string,
    identity: string | undefined,
    pins: readonly Pin[],
  ): Promise<number> {
    const db = ctx.db;
    const left = await new Meter(ctx).residual(Meter.STEP);
    const taken = pins.slice(
      0,
      Math.max(0, Math.min(left.databaseQueries, left.documentsRead, left.documentsWritten)),
    );
    const capabilities = secret === undefined ? undefined : new Capabilities(secret);
    await Promise.all(
      taken.map(async ({ field, seq, capability }) => {
        const held = await db
          .query("pins")
          .withIndex("by_writer_and_field", (q) => q.eq("writer", writer).eq("field", field))
          .unique();
        if (seq === undefined) {
          if (held !== null) await db.delete(held._id);
          return;
        }
        // A record the device still holds folds the writer's own entries placed past its base,
        // and the branch loads from the oldest base among them: the pin covers those too.
        const floor = await new Placements(db).floor(field, writer, seq);
        if (held !== null) {
          if (floor > held.seq) await db.patch(held._id, { seq: floor });
        } else if (Pins.#proven(capabilities, identity, field, capability))
          await db.insert("pins", { field, writer, seq: floor });
      }),
    );
    return taken.length;
  }

  static #proven(
    this: void,
    capabilities: Capabilities | undefined,
    identity: string | undefined,
    field: string,
    capability: Pin["capability"],
  ): boolean {
    if (capabilities === undefined || capability === undefined) return false;
    try {
      capabilities.check(identity, field, capability.seq, capability.cap);
      return true;
    } catch {
      return false;
    }
  }

  /** Release as many of `writer`'s pins as `meter` leaves room for; whether more remain. */
  static async release(
    this: void,
    db: MutationCtx["db"],
    writer: string,
    meter: Meter,
  ): Promise<boolean> {
    const room = await meter.room(Number.POSITIVE_INFINITY);
    const held = await db
      .query("pins")
      .withIndex("by_writer_and_field", (q) => q.eq("writer", writer))
      .take(room);
    await Promise.all(held.map((pin) => db.delete(pin._id)));
    return room > 0 && held.length === room;
  }
}
