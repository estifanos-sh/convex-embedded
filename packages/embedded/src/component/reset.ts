import { Keyrings } from "./keyring";
import { Meter } from "./meter";
import { View } from "./sequenced/view";
import type { Receipt } from "./sequenced/answers";
import { Writer } from "../sequence/writer";
import type { Doc, Id, MutationCtx, QueryCtx } from "./server";
import { CLEARED, Contract } from "./contract";
import { SCRUBBED, Stamp } from "./stamp";
import type { Cleared, Cost, Folded, Ids, Kept, Slices } from "../../../../docs/spec/sync/reset.md";

/** {@link Slices} */
export class Reset {
  constructor(private readonly ctx: MutationCtx) {}

  /** {@link Cost}, {@link Folded}, {@link Kept}, {@link Ids}, {@link Cleared} */
  async step(stamp: Id<"contracts">, slice: number): Promise<void> {
    const { ctx } = this;
    const row = await ctx.db.query("contracts").first();
    if (row?._id !== stamp || row.status.kind !== "reset") return;
    const progress = await Stamp.progress(ctx.db, stamp);
    if (progress?.slice !== slice || progress.status.kind === "remint") return;
    const meter = new Meter(ctx);
    const resume = Stamp.resume(progress.status);
    let index = resume?.index ?? 0;
    const kept = (): { index?: number } => (index === 0 ? {} : { index });
    const line = Meter.plus(Meter.STEP, Meter.LINE);
    if (resume === undefined || resume.kind === "read") {
      const keyrings = new Keyrings(ctx);
      const after = resume?.table === "keyrings" ? resume.after : 0;
      for await (const head of ctx.db
        .query("keyrings")
        .withIndex("by_creation_time", (q) => q.gte("_creationTime", after))) {
        await keyrings.refile(ctx, head);
        if ((await meter.shortfall(line)) !== undefined) {
          await Stamp.start(ctx, {
            kind: "read",
            table: "keyrings",
            after: head._creationTime,
            ...kept(),
          });
          return;
        }
      }
    }
    const cleared = resume?.kind === "clear" ? resume : undefined;
    // {@link Slices}
    const walked = [...CLEARED, ...SCRUBBED];
    const from = Math.max(
      0,
      walked.findIndex((table) => table === cleared?.table),
    );
    for (const table of walked.slice(from)) {
      const after = table === cleared?.table ? cleared.after : 0;
      for await (const doc of ctx.db
        .query(table)
        .withIndex("by_creation_time", (q) => q.gte("_creationTime", after))) {
        if ("writers" in doc) index = Math.max(index, doc.writers);
        if ("clocks" in doc) await Reset.#clock(ctx, doc.field, doc.clocks);
        if (table === "admissions" || table === "receipts") await Reset.#scrub(ctx, doc);
        else await ctx.db.delete(doc._id);
        if ((await meter.shortfall(line)) !== undefined) {
          await Stamp.start(ctx, { kind: "clear", table, after: doc._creationTime, ...kept() });
          return;
        }
      }
    }
    const last = await ctx.db.query("minted").first();
    const minted = Math.max(index, last === null ? 0 : last.index + 1);
    if (last === null) await ctx.db.insert("minted", { index: minted });
    else await ctx.db.patch("minted", last._id, { index: minted });
    await Stamp.start(ctx, {
      kind: "remint",
      table: "",
      after: 0,
      ...(minted === 0 ? {} : { index: minted }),
    });
  }

  /** {@link Kept} */
  static async #scrub(
    this: void,
    ctx: MutationCtx,
    doc: Doc<(typeof CLEARED)[number] | (typeof SCRUBBED)[number]>,
  ): Promise<void> {
    if ("collection" in doc) {
      const slot = doc.slot?.map(Reset.#scrubbed);
      const scrubbed = slot?.some((entry, at) => entry !== doc.slot?.[at]) === true;
      if (doc.deployed !== undefined || scrubbed)
        await ctx.db.patch("admissions", doc._id, {
          deployed: undefined,
          ...(scrubbed ? { slot } : {}),
        });
      return;
    }
    if (!("through" in doc && "entries" in doc)) return;
    const entries = doc.entries.map(Reset.#scrubbed);
    if (entries.every((entry, at) => entry === doc.entries[at])) return;
    await ctx.db.patch("receipts", doc._id, { entries });
  }

  /** {@link Kept} */
  static #scrubbed(this: void, receipt: Receipt): Receipt {
    if (!("held" in receipt || "bare" in receipt || "keyed" in receipt)) return receipt;
    const { held: _held, bare: _bare, keyed: _keyed, ...rest } = receipt;
    return rest;
  }

  /** {@link Ids} */
  static async #clock(
    this: void,
    ctx: MutationCtx,
    field: string,
    clocks: ArrayBuffer,
  ): Promise<void> {
    const clock = View.decode(clocks).get(Writer.deployment().hex);
    if (clock === 0) return;
    const kept = await ctx.db
      .query("fieldClocks")
      .withIndex("by_field", (q) => q.eq("field", field))
      .unique();
    if (kept === null) await ctx.db.insert("fieldClocks", { field, clock });
    else if (kept.clock < clock) await ctx.db.patch("fieldClocks", kept._id, { clock });
  }

  /** {@link Folded} */
  static async waiting(this: void, db: QueryCtx["db"]): Promise<{ folds: boolean }> {
    const { row } = await Contract.open(db);
    if (row?.status.kind !== "reset") return { folds: true };
    const progress = await Stamp.progress(db, row._id);
    const status = progress?.status;
    if (status?.kind === "clear" || status?.kind === "remint") return { folds: false };
    return { folds: true };
  }
}
