import { Meter } from "../meter";
import type { Usage } from "../../lib/limit";
import type { MutationCtx, QueryCtx } from "../server";
import type { Pin, PinAnswer } from "./answers";
import { Capabilities, type CapabilityCode } from "./capabilities";
import { Floors } from "./floors";
import { Retired } from "./retired";
import type {
  Carried,
  Held,
  Opened,
  Retired as RetiredLaw,
  Written,
} from "../../../../../docs/spec/fields/pins.yaml";
import type { Follow } from "../../../../../docs/spec/fields/disclosure.yaml";

/** What one first pin spends: its own row read and written, and its field's floor read. */
const PIN = { databaseQueries: 3, documentsRead: 3, documentsWritten: 1 };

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

  /**
   * {@link Held}, {@link Written}: a hold's first pins, its caller having read `writer` unretired
   * ({@link RetiredLaw}).
   */
  static async held(
    this: void,
    ctx: MutationCtx,
    secret: Uint8Array | undefined,
    writer: string,
    identity: string | undefined,
    pins: readonly Pin[],
  ): Promise<PinAnswer[]> {
    const db = ctx.db;
    const capabilities = secret === undefined ? undefined : new Capabilities(secret);
    const floors = new Floors(db);
    const taking = await Pins.room(ctx, pins, PIN);
    const [held, refusals] = await Promise.all([
      Pins.rows(db, writer, taking),
      Promise.all(
        taking.map(async ({ field, seq, capability }): Promise<CapabilityCode | undefined> =>
          seq === undefined
            ? "capabilityMissing"
            : await Pins.refusal(capabilities, floors, identity, field, capability),
        ),
      ),
    ]);
    return await Promise.all(
      taking.map(async ({ field, seq }, at): Promise<PinAnswer> => {
        if (held[at] !== null) return null;
        const refusal = refusals[at];
        if (refusal !== undefined || seq === undefined)
          return { code: "EMBEDDED_INVALID_ARGUMENT", refusal: refusal ?? "capabilityMissing" };
        await db.insert("pins", { field, writer, seq });
        return null;
      }),
    );
  }

  /** {@link Opened}, {@link RetiredLaw}: each answered with the seq the writer's pin stands at. */
  static async opened(
    this: void,
    ctx: MutationCtx,
    writer: string,
    fields: readonly { field: string; seq: number }[],
  ): Promise<number[]> {
    if (fields.length === 0 || (await new Retired(ctx.db).has(writer))) return [];
    const taking = await Pins.room(ctx, fields, PIN);
    const floors = new Floors(ctx.db);
    const held = await Pins.rows(ctx.db, writer, taking);
    return await Promise.all(
      taking.map(async ({ field, seq }, at) => {
        const own = held[at];
        if (own !== null && own !== undefined) return own.seq;
        const pinned = (await floors.above(field, seq)) ? await floors.of(field) : seq;
        await ctx.db.insert("pins", { field, writer, seq: pinned });
        return pinned;
      }),
    );
  }

  /** The first of `pins`, `each` apiece, one metrics read holds room for, to a repeated field. */
  static async room<Each extends { field: string }>(
    this: void,
    ctx: MutationCtx,
    pins: readonly Each[],
    each: Partial<Usage>,
  ): Promise<Each[]> {
    const metrics = await new Meter(ctx).metrics();
    const reserve = Meter.plus(Meter.STEP, Meter.LINE);
    const room =
      Meter.short(metrics, reserve) === undefined ? Meter.many(metrics, each, reserve) : 0;
    const taking: Each[] = [];
    const named = new Set<string>();
    for (const pin of pins) {
      if (taking.length >= room || named.has(pin.field)) break;
      named.add(pin.field);
      taking.push(pin);
    }
    return taking;
  }

  static async rows(
    this: void,
    db: QueryCtx["db"],
    writer: string,
    pins: readonly { field: string }[],
  ) {
    return await Promise.all(
      pins.map(({ field }) =>
        db
          .query("pins")
          .withIndex("by_writer_and_field", (q) => q.eq("writer", writer).eq("field", field))
          .unique(),
      ),
    );
  }

  /** Why `capability` does not show `field` disclosed to `identity`; nothing when it does. */
  static async refusal(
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
}
