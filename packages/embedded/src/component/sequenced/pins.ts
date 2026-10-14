import { type Infer, v } from "convex/values";

import { Meter } from "../meter";
import type { MutationCtx, QueryCtx } from "../server";
import { Capabilities, type CapabilityCode, capabilityValidator } from "./capabilities";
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
 * The deployment's answer to one pin a push carried, in the order carried: `null` once it took
 * it (raised, released or started), or the typed refusal of a first pin whose capability is not
 * this deployment's for the caller and field, which pins nothing. A refused pin's device holds no
 * pin of the field: it discloses the field again through a page and pins it under the capability
 * that page hands it.
 */
export const pinAnswerValidator = v.union(
  v.null(),
  v.object({
    code: v.literal("EMBEDDED_INVALID_ARGUMENT"),
    refusal: v.union(
      v.literal("capabilityMissing"),
      v.literal("capabilityForeign"),
      v.literal("capabilityStale"),
    ),
  }),
);
export type PinAnswer = Infer<typeof pinAnswerValidator>;

/**
 * Each replica's pin of each field its device holds (`pins`, protocol §6 "Pins"): the lowest base
 * among the device's unresolved records of the field, or the seq it holds the field at when it has
 * none. A field's floor never passes the lowest live pin, so a record still on a device, offline or
 * behind a slow push, stands on a base the field keeps. A pin moves only up, by its replica's own
 * pushes, and leaves only when its replica releases it, its replica is retired (its store cleared:
 * the remove its device sends for it) or a push of its writer is reclaimed: never by time. Only the replica's pushes write its rows, and a sequencer batch reads them only below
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
   * step's reserve; answers each one it took up, in order, and the device carries the rest again.
   * A pin raises the writer's own, releases it, or, for a field the writer holds no pin of, starts
   * one once its capability is this deployment's for `identity`: a replica pins only a field a
   * page disclosed to it. A first pin the capability does not prove pins nothing and is answered
   * with its refusal.
   */
  static async apply(
    this: void,
    ctx: MutationCtx,
    secret: Uint8Array | undefined,
    writer: string,
    identity: string | undefined,
    pins: readonly Pin[],
  ): Promise<PinAnswer[]> {
    const db = ctx.db;
    const left = await new Meter(ctx).residual(Meter.STEP);
    const taken = pins.slice(
      0,
      Math.max(0, Math.min(left.databaseQueries, left.documentsRead, left.documentsWritten)),
    );
    const capabilities = secret === undefined ? undefined : new Capabilities(secret);
    return await Promise.all(
      taken.map(async ({ field, seq, capability }): Promise<PinAnswer> => {
        const held = await db
          .query("pins")
          .withIndex("by_writer_and_field", (q) => q.eq("writer", writer).eq("field", field))
          .unique();
        if (seq === undefined) {
          if (held !== null) await db.delete(held._id);
          return null;
        }
        if (held === null) {
          const refusal = Pins.#refusal(capabilities, identity, field, capability);
          if (refusal !== undefined) return { code: "EMBEDDED_INVALID_ARGUMENT", refusal };
        }
        // A record the device still holds folds the writer's own entries placed past its base,
        // and the branch loads from the oldest base among them: the pin covers those too.
        const floor = await new Placements(db).floor(field, writer, seq);
        if (held === null) await db.insert("pins", { field, writer, seq: floor });
        else if (floor > held.seq) await db.patch(held._id, { seq: floor });
        return null;
      }),
    );
  }

  /** Why `capability` does not show `field` disclosed to `identity`; nothing when it does. */
  static #refusal(
    this: void,
    capabilities: Capabilities | undefined,
    identity: string | undefined,
    field: string,
    capability: Pin["capability"],
  ): CapabilityCode | undefined {
    if (capability === undefined) return "capabilityMissing";
    // No secret, no seal: nothing this deployment minted.
    if (capabilities === undefined) return "capabilityForeign";
    return capabilities.refusal(identity, field, capability.seq, capability.cap);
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
