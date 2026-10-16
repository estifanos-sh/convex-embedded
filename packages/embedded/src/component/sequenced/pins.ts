import { type Infer, v } from "convex/values";

import { Meter } from "../meter";
import type { MutationCtx, QueryCtx } from "../server";
import { Capabilities, type CapabilityCode, capabilityValidator } from "./capabilities";
import { Detached } from "./detached";
import { Retention } from "./retention";
import { Placements } from "./placements";

/**
 * One field's pin as a replica's push carries it: the seq every record its device may still push
 * of the field reads at or above, the lowest floor among them (a record's base, or for a plain
 * text the lowest base among the field's records pending when it was authored, which its `B`
 * folds; architecture v2 §3.5), or the seq the device holds the field at when none is pending;
 * with the capability a page or feed handed the device for it, which a first pin shows; no seq
 * releases it.
 */
export const pinValidator = v.object({
  field: v.string(),
  seq: v.optional(v.number()),
  capability: v.optional(capabilityValidator),
});
export type Pin = Infer<typeof pinValidator>;

/** What one pin spends before its floor's walk: its own row read and written. */
const PIN = { databaseQueries: 2, documentsRead: 2, documentsWritten: 1 };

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
 * Each replica's pin of each field its device holds (`pins`, protocol §6 "Pins"): the lowest floor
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
   * Apply `writer`'s carried pins in order, one at a time while the transaction holds room for
   * one past a step's reserve; answers each one it took up, in order, and the device carries the
   * rest again, so no call reads past what it holds. A pin raises the writer's own, releases it,
   * or, for a field the writer holds no pin of, starts one once its capability is this
   * deployment's for `identity`: a replica pins only a field a page disclosed to it. A first pin
   * the capability does not prove pins nothing and is answered with its refusal.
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
    const meter = new Meter(ctx);
    const capabilities = secret === undefined ? undefined : new Capabilities(secret);
    const answers: PinAnswer[] = [];
    for (const { field, seq, capability } of pins) {
      if (!(await meter.reserve(Meter.plus(Meter.STEP, PIN)))) break;
      const held = await db
        .query("pins")
        .withIndex("by_writer_and_field", (q) => q.eq("writer", writer).eq("field", field))
        .unique();
      if (seq === undefined) {
        if (held !== null) {
          await db.delete(held._id);
          await new Detached(ctx).wake(field);
          await Retention.wake(ctx, field);
        }
        answers.push(null);
        continue;
      }
      if (held === null) {
        const refusal = Pins.#refusal(capabilities, identity, field, capability);
        if (refusal !== undefined) {
          answers.push({ code: "EMBEDDED_INVALID_ARGUMENT", refusal });
          continue;
        }
      }
      // A record the device still holds folds the writer's own entries placed past its base,
      // and the branch loads from the oldest base among them: the pin covers those too.
      const floor = await new Placements(db).floor(field, writer, seq, meter);
      if (floor === undefined) break;
      // A raise wakes no floor pass: the field's next placement, a batch's or a hosted write's,
      // moves its floor past it, so a pin raised on every push schedules nothing.
      if (held === null) await db.insert("pins", { field, writer, seq: floor });
      else if (floor > held.seq) await db.patch(held._id, { seq: floor });
      answers.push(null);
    }
    return answers;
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

  /**
   * Release as many of `writer`'s pins as `meter` leaves room for, waking each field whose
   * collection waits on them (`Detached`); whether more remain.
   */
  static async release(
    this: void,
    ctx: MutationCtx,
    writer: string,
    meter: Meter,
  ): Promise<boolean> {
    const room = await meter.room(Number.POSITIVE_INFINITY);
    const held = await ctx.db
      .query("pins")
      .withIndex("by_writer_and_field", (q) => q.eq("writer", writer))
      .take(room);
    const detached = new Detached(ctx);
    await Promise.all(
      held.map(async (pin) => {
        await ctx.db.delete(pin._id);
        await detached.wake(pin.field);
        await Retention.wake(ctx, pin.field);
      }),
    );
    return room > 0 && held.length === room;
  }
}
