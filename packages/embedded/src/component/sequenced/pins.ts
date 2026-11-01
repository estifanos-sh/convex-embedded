import { Meter } from "../meter";
import type { MutationCtx, QueryCtx } from "../server";
import type { Pin, PinAnswer } from "./answers";
import { Capabilities, type CapabilityCode } from "./capabilities";
import { Detached } from "./detached";
import { Floors } from "./floors";
import { Retention } from "./retention";
import { Retired } from "./retired";
import type { Handles } from "./handles";
import type {
  Carried,
  Held,
  Retired as RetiredLaw,
} from "../../../../../docs/spec/fields/pins.yaml";
import type { Follow } from "../../../../../docs/spec/fields/disclosure.yaml";

/** What one pin spends before its floor's walk: its own row read and written. */
const PIN = { databaseQueries: 3, documentsRead: 3, documentsWritten: 1 };

const HELD = Meter.plus(Meter.plus(Meter.STEP, Meter.LINE), {
  databaseQueries: 3,
  documentsRead: 3,
  documentsWritten: 1,
});

/**
 * Each replica's pin of each field its device holds (`pins`, {@link Carried}): the lowest
 * floor among the device's unresolved records of the field, or the seq it holds the field at when
 * it has none. A field's floor never passes the lowest live pin, so a record still on a device,
 * offline or behind a slow push, stands on a base the field keeps. A pin moves only up, by its
 * replica's own pushes, and leaves only when its replica releases it, its replica is retired (its
 * store cleared: the remove its device sends for it) or a push of its writer is reclaimed: never by
 * time. Only the replica's pushes write its rows, and a sequencer batch reads them only below where
 * its floor would move, so a push meets no batch.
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
   * Pin each field of `follows` at the seq its write or Head entry stands on, where `writer`
   * holds no pin of it: the fields a merged or Head'ed record writes, which its answer's `follow`
   * names, and those its run queued a Head entry in, which its `heads` names, so a field its run
   * detached keeps the record's entry until its device reads it ({@link Follow}), never below the
   * field's floor. The device takes the pin up with the answer. A retired writer pins nothing
   * ({@link RetiredLaw}).
   */
  static async follow(
    this: void,
    db: MutationCtx["db"],
    writer: string,
    follows: readonly { field: string; seq: number }[],
  ): Promise<void> {
    if (await new Retired(db).has(writer)) return;
    const floors = new Floors(db);
    for (const { field, seq } of follows) {
      const held = await db
        .query("pins")
        .withIndex("by_writer_and_field", (q) => q.eq("writer", writer).eq("field", field))
        .unique();
      if (held !== null) continue;
      const floor = (await floors.above(field, seq)) ? await floors.of(field) : seq;
      await db.insert("pins", { field, writer, seq: floor });
    }
  }

  /** {@link Held}, {@link RetiredLaw} */
  static async held(
    this: void,
    ctx: MutationCtx,
    secret: Uint8Array | undefined,
    writer: string,
    identity: string | undefined,
    pins: readonly Pin[],
  ): Promise<PinAnswer[]> {
    const db = ctx.db;
    if (await new Retired(db).has(writer)) return [];
    const meter = new Meter(ctx);
    const capabilities = secret === undefined ? undefined : new Capabilities(secret);
    const floors = new Floors(db);
    const answers: PinAnswer[] = [];
    for (const { field, seq, capability } of pins) {
      if (!(await meter.reserve(HELD))) break;
      const held = await db
        .query("pins")
        .withIndex("by_writer_and_field", (q) => q.eq("writer", writer).eq("field", field))
        .unique();
      if (held !== null) {
        answers.push(null);
        continue;
      }
      if (seq === undefined || capability === undefined) {
        answers.push({ code: "EMBEDDED_INVALID_ARGUMENT", refusal: "capabilityMissing" });
        continue;
      }
      const refusal = await Pins.#refusal(capabilities, floors, identity, field, capability);
      if (refusal !== undefined) {
        answers.push({ code: "EMBEDDED_INVALID_ARGUMENT", refusal });
        continue;
      }
      await db.insert("pins", { field, writer, seq });
      answers.push(null);
    }
    return answers;
  }

  /**
   * Apply `writer`'s carried pins in order, one at a time while the transaction holds room for
   * one past a step's reserve; answers each one it took up, in order, and the device carries the
   * rest again, so no call reads past what it holds. A pin raises the writer's own, releases it,
   * or, for a field the writer holds no pin of, starts one once its capability is this
   * deployment's for `identity`: a replica pins only a field a page disclosed to it. A first pin
   * the capability does not prove pins nothing and is answered with its refusal. A retired writer
   * takes none ({@link RetiredLaw}).
   */
  static async apply(
    this: void,
    ctx: MutationCtx,
    secret: Uint8Array | undefined,
    writer: string,
    identity: string | undefined,
    pins: readonly Pin[],
    handles: Handles | undefined,
  ): Promise<PinAnswer[]> {
    const db = ctx.db;
    if (await new Retired(db).has(writer)) return [];
    const meter = new Meter(ctx);
    const capabilities = secret === undefined ? undefined : new Capabilities(secret);
    const floors = new Floors(db);
    const answers: PinAnswer[] = [];
    const released: string[] = [];
    for (const { field, seq, capability } of pins) {
      if (!(await meter.reserve(Meter.plus(Meter.STEP, PIN)))) break;
      const held = await db
        .query("pins")
        .withIndex("by_writer_and_field", (q) => q.eq("writer", writer).eq("field", field))
        .unique();
      if (seq === undefined) {
        if (held !== null) {
          await db.delete(held._id);
          await new Detached(ctx, handles).wake(field);
          released.push(field);
        }
        answers.push(null);
        continue;
      }
      if (held === null) {
        const refusal = await Pins.#refusal(capabilities, floors, identity, field, capability);
        if (refusal !== undefined) {
          answers.push({ code: "EMBEDDED_INVALID_ARGUMENT", refusal });
          continue;
        }
      }
      // A raise wakes no floor pass: the field's next placement, a batch's or a hosted write's,
      // moves its floor past it, so a pin raised on every push schedules nothing.
      if (held === null) await db.insert("pins", { field, writer, seq });
      else if (seq > held.seq) await db.patch(held._id, { seq });
      answers.push(null);
    }
    await Retention.wake(ctx, released);
    return answers;
  }

  /** Why `capability` does not show `field` disclosed to `identity`; nothing when it does. */
  static async #refusal(
    this: void,
    capabilities: Capabilities | undefined,
    floors: Floors,
    identity: string | undefined,
    field: string,
    capability: Pin["capability"],
  ): Promise<CapabilityCode | undefined> {
    if (capability === undefined) return "capabilityMissing";
    // No secret, no seal: nothing this deployment minted.
    if (capabilities === undefined) return "capabilityForeign";
    return (
      capabilities.refusal(identity, field, capability.seq, capability.cap) ??
      ((await floors.above(field, capability.seq)) ? "capabilityStale" : undefined)
    );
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
    handles: Handles | undefined,
  ): Promise<boolean> {
    const room = await meter.room(Number.POSITIVE_INFINITY);
    const held = await ctx.db
      .query("pins")
      .withIndex("by_writer_and_field", (q) => q.eq("writer", writer))
      .take(room);
    const detached = new Detached(ctx, handles);
    await Promise.all(
      held.map(async (pin) => {
        await ctx.db.delete(pin._id);
        await detached.wake(pin.field);
      }),
    );
    await Retention.wake(
      ctx,
      held.map((pin) => pin.field),
    );
    return room > 0 && held.length === room;
  }
}
