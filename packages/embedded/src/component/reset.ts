import { UNFOLDED } from "./chunked/version";
import { Meter } from "./meter";
import type { Doc, Id, MutationCtx, QueryCtx } from "./server";
import { CLEARED, Stamp } from "./stamp";
import type { Cost, Folded, Slices } from "../../../../docs/spec/sync/reset.md";

/** {@link Slices} */
export class Reset {
  constructor(private readonly ctx: MutationCtx) {}

  /** {@link Cost}, {@link Folded} */
  async step(stamp: Id<"contracts">, slice: number): Promise<void> {
    const { ctx } = this;
    const row = await ctx.db.query("contracts").first();
    if (row?._id !== stamp || !row.resetting) return;
    const progress = await Stamp.progress(ctx.db, stamp);
    if (progress?.slice !== slice) return;
    const meter = new Meter(ctx);
    const { resume } = progress;
    const line = Meter.plus(Meter.STEP, Meter.LINE);
    if (resume === undefined || resume.read === true) {
      const controls = new Map<string, Doc<"chunkHeads"> | null>();
      for await (const doc of ctx.db
        .query("chunkRows")
        .withIndex("by_creation_time", (q) => q.gte("_creationTime", resume?.after ?? 0))) {
        const at = { table: "chunkRows", after: doc._creationTime, read: true } as const;
        if (await this.#unfolded(doc, controls)) {
          await ctx.db.patch("slices", progress._id, { resume: at, waits: doc.field });
          return;
        }
        if ((await meter.shortfall(line)) !== undefined) {
          await Stamp.start(ctx, at);
          return;
        }
      }
    }
    const cleared = resume?.read === true ? undefined : resume;
    // A table no longer cleared (a deploy between two slices) resumes nowhere: the slice reads all.
    const from = Math.max(
      0,
      CLEARED.findIndex((table) => table === cleared?.table),
    );
    for (const table of CLEARED.slice(from)) {
      const after = table === cleared?.table ? cleared.after : 0;
      for await (const doc of ctx.db
        .query(table)
        .withIndex("by_creation_time", (q) => q.gte("_creationTime", after))) {
        await ctx.db.delete(doc._id);
        if ((await meter.shortfall(line)) !== undefined) {
          await Stamp.start(ctx, { table, after: doc._creationTime });
          return;
        }
      }
    }
    await ctx.db.patch("contracts", row._id, { resetting: false });
  }

  /** {@link Folded}: whether `doc` lies past its field's cursor, of a field no wedge holds. */
  async #unfolded(
    doc: Doc<"chunkRows">,
    controls: Map<string, Doc<"chunkHeads"> | null>,
  ): Promise<boolean> {
    const control = controls.has(doc.field)
      ? (controls.get(doc.field) ?? null)
      : await this.ctx.db
          .query("chunkHeads")
          .withIndex("by_field", (q) => q.eq("field", doc.field))
          .first();
    controls.set(doc.field, control);
    if (control?.wedge !== undefined) return false;
    const { ts, seq } = control?.cursor ?? UNFOLDED;
    const at = doc.ts;
    return typeof at !== "bigint" || at > ts || (at === ts && doc.seq > seq);
  }

  /**
   * {@link Folded}: whether a settle folds, which it does under any stamp until a reset's clearing
   * begins, and the slice waiting on the fold of `field`, which the settle's commit schedules
   * again ({@link wake}).
   */
  static async settles(
    this: void,
    db: QueryCtx["db"],
    field: string,
  ): Promise<{ folds: boolean; waits?: Doc<"slices"> }> {
    const row = await Stamp.row(db);
    if (row?.resetting !== true) return { folds: true };
    const progress = await Stamp.progress(db, row._id);
    if (progress?.resume !== undefined && progress.resume.read !== true) return { folds: false };
    return progress?.waits === field ? { folds: true, waits: progress } : { folds: true };
  }

  /** {@link Folded}: the slice after `waits`, which reads again the row it stopped at. */
  static async wake(this: void, ctx: MutationCtx, waits: Doc<"slices"> | undefined): Promise<void> {
    if (waits !== undefined) await Stamp.start(ctx, waits.resume);
  }
}
