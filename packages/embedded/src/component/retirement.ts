import { Meter } from "./meter";
import type { MutationCtx } from "./server";
import type { Retired } from "../../../../docs/spec/sync/retention.yaml";

/** {@link Retired} */
export class Retirement {
  readonly #meter: Meter;
  readonly #line = Meter.plus(Meter.STEP, Meter.LINE);

  constructor(private readonly ctx: MutationCtx) {
    this.#meter = new Meter(ctx);
  }

  /** {@link Retired} */
  async step(writer: string, replica: string): Promise<boolean> {
    const { db } = this.ctx;
    // docs/spec/mutations/admission.yaml, Slot
    const row = await db
      .query("admissions")
      .withIndex("by_writer", (q) => q.eq("writer", writer))
      .unique();
    if (row?.slot !== undefined) await db.patch("admissions", row._id, { slot: undefined });
    for await (const { _id } of db
      .query("superseded")
      .withIndex("by_claimed", (q) => q.eq("claimed", writer))) {
      await db.delete("superseded", _id);
      if (await this.#spent()) return true;
    }
    for await (const { _id } of db
      .query("passed")
      .withIndex("by_claimed", (q) => q.eq("claimed", writer))) {
      await db.delete("passed", _id);
      if (await this.#spent()) return true;
    }
    for await (const { _id } of db
      .query("passed")
      .withIndex("by_writer", (q) => q.eq("writer", writer))) {
      await db.delete("passed", _id);
      if (await this.#spent()) return true;
    }
    for await (const { _id } of db
      .query("receipts")
      .withIndex("by_writer_and_through_and_from", (q) => q.eq("writer", writer))) {
      await db.delete("receipts", _id);
      if (await this.#spent()) return true;
    }
    const filed = await db
      .query("ancestry")
      .withIndex("by_hex", (q) => q.eq("hex", writer))
      .first();
    // docs/spec/sync/pages.yaml, Unreturned
    const heir = await db
      .query("heirs")
      .withIndex("by_writer", (q) => q.eq("writer", writer))
      .unique();
    for (const root of new Set([filed?.root, heir?.root]))
      if (root !== undefined)
        for await (const { _id } of db
          .query("asks")
          .withIndex("by_root_and_slot", (q) => q.eq("root", root))) {
          await db.delete("asks", _id);
          if (await this.#spent()) return true;
        }
    if (heir !== null) await db.delete("heirs", heir._id);
    for await (const { _id } of db
      .query("amends")
      .withIndex("by_writer_and_counter", (q) => q.eq("writer", writer))) {
      await db.delete("amends", _id);
      if (await this.#spent()) return true;
    }
    for await (const { _id } of db
      .query("denials")
      .withIndex("by_writer", (q) => q.eq("writer", writer))) {
      await db.delete("denials", _id);
      if (await this.#spent()) return true;
    }
    for await (const { _id } of db
      .query("uploads")
      .withIndex("by_replicaid_and_status", (q) =>
        q.eq("replicaId", replica).eq("status.kind", "reserved"),
      )) {
      await db.delete("uploads", _id);
      if (await this.#spent()) return true;
    }
    return false;
  }

  async #spent(): Promise<boolean> {
    return (await this.#meter.shortfall(this.#line)) !== undefined;
  }
}
