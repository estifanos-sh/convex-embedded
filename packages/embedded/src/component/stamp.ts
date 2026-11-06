import { ConvexError } from "convex/values";

import { CURRENT_WIRE_CONTRACT_ID, EMBEDDED_PROTOCOL_MISMATCH } from "../contract/wire";
import { internal } from "./_generated/api";
import type { Declared, Handed } from "./reset";
import type { Handles } from "./sequenced/handles";
import { Secret } from "./sequenced/secret";
import type { Doc, Id, MutationCtx, QueryCtx } from "./server";
import type {
  Adopted,
  Declared as DeclaredLaw,
  Epoch,
  Job,
  Pushed,
  Stamp as StampLaw,
} from "../../../../docs/spec/sync/reset.md";
import type { Sealed } from "../../../../docs/spec/sync/pages.yaml";

/**
 * Every table holding state a wire contract wrote: detached markers first, each with its field's
 * head and kept value, which its row's deletion was collecting; then heads, so a field a slice has
 * begun reads as gone to every path that finds it by its head, its value kept as it goes (`Kept`).
 * The rows a contract does not shape stay: a row's lineage (`insertions`, `mints`, `minters`, and
 * its lineage in `rendered`), the revisions, the deployment's secret (`keys`) and the driver's row
 * (`sequencers`).
 */
export const CLEARED = [
  "detached",
  "heads",
  "manifests",
  "plans",
  "searchDuties",
  "searchMarks",
  "rendered",
  "floors",
  "sweeps",
  "owed",
  "snapshots",
  "pins",
  "retired",
  "queueNames",
  "queue",
  "records",
  "placements",
  "swept",
  "replaced",
  "logPages",
  "versions",
  "tracks",
  "folds",
  "foldSpaces",
  "ids",
  "pageRetirements",
  "orderPages",
  "viewPages",
  "admissions",
  "receipts",
  "ancestry",
  "uploads",
  "passes",
  "audits",
  "joinFields",
  "joinCheckpoints",
  "joinRows",
  "joinValues",
  "joinBases",
  "joinParts",
  "joinEffects",
  "joins",
] as const;

export type Cleared = (typeof CLEARED)[number];

/**
 * Where the component's state stands against the wire contract this build speaks
 * ({@link StampLaw}): written under it (or none held at all), being reset to it, or
 * written under another (or before any contract was stamped) with no reset begun.
 */
export type Standing = "current" | "resetting" | "stale";

/**
 * The wire contract the component's state was written under (`contracts`, one row): a release
 * that rotates the contract finds the row naming another, and every call that reads or writes the
 * component's state is refused until a device's `reset` has cleared what the older contract
 * wrote (`Reset`). The row is read by every such call, so the reset's last slice, which makes it
 * current, is the event that runs every call refused meanwhile again.
 */
export class Stamp {
  constructor(private readonly db: QueryCtx["db"]) {}

  /** The standing; a component holding no state is current under any stamp, or none. */
  async read(): Promise<Standing> {
    const row = await this.db.query("contracts").first();
    if (row?.resetting === true) return "resetting";
    if (row?.wire === CURRENT_WIRE_CONTRACT_ID) return "current";
    return (await Stamp.empty(this.db)) ? "current" : "stale";
  }

  /** Refuses a call unless the state is current: nothing is read across contracts. */
  async ensure(): Promise<void> {
    if ((await this.read()) !== "current") throw Stamp.#refused();
  }

  /** A mutation's {@link ensure}, which stamps a component holding no state current. */
  static async admit(this: void, ctx: MutationCtx): Promise<void> {
    const row = await ctx.db.query("contracts").first();
    if (row?.resetting !== true && row?.wire === CURRENT_WIRE_CONTRACT_ID) return;
    if (row?.resetting === true || !(await Stamp.empty(ctx.db))) throw Stamp.#refused();
    await Stamp.#stamp(ctx, false);
  }

  /**
   * The state's epoch, begun by its first stamp or the latest reset, so a device holding what
   * another epoch replicated, of this deployment or another, knows its store is not of this state
   * ({@link Epoch}); `first` while no reset began one ({@link Adopted}). `null` before the first
   * stamp.
   */
  async epoch(): Promise<{ id: string; first: boolean } | null> {
    const latest = await this.db.query("epochs").order("desc").first();
    if (latest === null) return null;
    const first = await this.db.query("epochs").order("asc").first();
    return { id: latest._id, first: first?._id === latest._id };
  }

  /**
   * Refuses a push naming another epoch than the state is at ({@link Pushed}); one naming none is
   * of a store that read the state before its first stamp, which the first epoch continues and a
   * reset ends ({@link Adopted}). Read in the transaction of the push's write, before its stamp.
   */
  static async pushed(this: void, db: QueryCtx["db"], epoch: string | null): Promise<void> {
    const latest = await db.query("epochs").order("desc").first();
    const refused =
      epoch === null
        ? latest !== null && (await db.query("epochs").order("asc").first())?._id !== latest._id
        : epoch !== latest?._id;
    if (refused)
      throw new ConvexError({
        code: EMBEDDED_PROTOCOL_MISMATCH,
        expected: [CURRENT_WIRE_CONTRACT_ID],
        message: "The push names another epoch of the deployment's embedded state than it holds.",
      });
  }

  /**
   * Begins the reset of state of another contract, unless it runs or the state is current: a
   * component holding no such state is stamped at once, with nothing to clear. A reset begins a
   * new epoch.
   */
  static async begin(
    this: void,
    ctx: MutationCtx,
    handles: Handles | undefined,
    declared: Declared,
  ): Promise<void> {
    const standing = await new Stamp(ctx.db).read();
    if (standing === "resetting") return;
    await Stamp.#stamp(ctx, standing === "stale");
    if (standing !== "stale") return;
    await ctx.db.insert("epochs", {});
    await Stamp.start(ctx, handles, declared);
  }

  /** Whether no table the reset clears holds a row, and no value is kept to place: one read of each. */
  static async empty(this: void, db: QueryCtx["db"]): Promise<boolean> {
    for (const table of CLEARED) if ((await Stamp.#first(db, table)) !== null) return false;
    return (await Stamp.untried(db)) === null;
  }

  /**
   * Schedules the next slice, naming it beside the stamp ({@link Job}), and writes `declared`, the
   * fields a release's `reset` call handed, on the stamp when one did.
   */
  static async start(
    this: void,
    ctx: MutationCtx,
    handles: Handles | undefined,
    declared?: Declared,
    handed?: Handed,
  ): Promise<void> {
    const row = await ctx.db.query("contracts").first();
    if (row === null) return;
    const held = await ctx.db.query("slices").first();
    const slice = (held?.stamp === row._id ? held.slice : 0) + 1;
    const job = await ctx.scheduler.runAfter(0, internal.steps.reset, {
      stamp: row._id,
      slice,
      ...(handles === undefined ? {} : { handles }),
      ...(handed === undefined ? {} : { handed }),
    });
    const named = { stamp: row._id, job, slice };
    if (held === null) await ctx.db.insert("slices", named);
    else await ctx.db.replace("slices", held._id, named);
    if (declared !== undefined) await ctx.db.patch("contracts", row._id, { declared });
  }

  static async progress(
    this: void,
    db: QueryCtx["db"],
    stamp: Id<"contracts">,
  ): Promise<Doc<"slices"> | null> {
    const progress = await db.query("slices").first();
    return progress?.stamp === stamp ? progress : null;
  }

  /**
   * Whether the reset runs with no slice to run next: the one named beside the stamp failed, was
   * canceled, or is gone. A query reading it is run again when that slice's state moves.
   */
  static async stalled(this: void, db: QueryCtx["db"]): Promise<boolean> {
    const row = await db.query("contracts").first();
    if (row === null || !row.resetting) return false;
    const progress = await Stamp.progress(db, row._id);
    const job = progress === null ? null : await db.system.get(progress.job);
    return job === null || (job.state.kind !== "pending" && job.state.kind !== "inProgress");
  }

  /**
   * Writes `declared` on the stamp of a reset under way, and schedules a slice again when it has
   * stalled: every slice after it places by the release whose call this is ({@link DeclaredLaw}).
   */
  static async revive(
    this: void,
    ctx: MutationCtx,
    handles: Handles | undefined,
    declared: Declared,
  ): Promise<void> {
    const row = await ctx.db.query("contracts").first();
    if (row === null || !row.resetting) return;
    if (await Stamp.stalled(ctx.db)) await Stamp.start(ctx, handles, declared);
    else await ctx.db.patch("contracts", row._id, { declared });
  }

  /**
   * The restore under way: this contract's, of the latest reset begun. A value one refused is
   * planned again by a later reset, or by a release rotating the contract.
   */
  static async attempt(this: void, db: QueryCtx["db"]): Promise<string> {
    const epoch = await db.query("epochs").order("desc").first();
    return `${CURRENT_WIRE_CONTRACT_ID}/${epoch?._id ?? ""}`;
  }

  /** A header the restore under way has not refused, if any. */
  static async untried(this: void, db: QueryCtx["db"]): Promise<Doc<"kept"> | null> {
    const attempt = await Stamp.attempt(db);
    return (
      (await db
        .query("kept")
        .withIndex("by_part_and_tried", (q) => q.eq("part", 0).lt("tried", attempt))
        .first()) ??
      (await db
        .query("kept")
        .withIndex("by_part_and_tried", (q) => q.eq("part", 0).gt("tried", attempt))
        .first())
    );
  }

  /**
   * Writes the stamp naming this contract, unless it does with the same `resetting`; a stamp
   * saying no reset runs on state with no epoch begins its first. Every stamp makes the secret
   * where none is held ({@link Sealed}).
   */
  static async #stamp(this: void, ctx: MutationCtx, resetting: boolean): Promise<void> {
    await Secret.open(ctx.db);
    if (!resetting && (await ctx.db.query("epochs").first()) === null)
      await ctx.db.insert("epochs", {});
    const row = await ctx.db.query("contracts").first();
    if (row?.wire === CURRENT_WIRE_CONTRACT_ID && row.resetting === resetting) return;
    const stamp = { wire: CURRENT_WIRE_CONTRACT_ID, resetting };
    if (row === null) await ctx.db.insert("contracts", stamp);
    else await ctx.db.replace("contracts", row._id, stamp);
  }

  /** {@link Sealed} */
  static unsealed(this: void): ConvexError<{ code: string; expected: string[]; message: string }> {
    return new ConvexError({
      code: EMBEDDED_PROTOCOL_MISMATCH,
      expected: [CURRENT_WIRE_CONTRACT_ID],
      message:
        "The deployment holds no secret to seal a page's span under until a device's reset makes it.",
    });
  }

  static #refused(this: void): ConvexError<{ code: string; expected: string[]; message: string }> {
    return new ConvexError({
      code: EMBEDDED_PROTOCOL_MISMATCH,
      expected: [CURRENT_WIRE_CONTRACT_ID],
      message: `The deployment's embedded state is written under another wire contract than ${CURRENT_WIRE_CONTRACT_ID}, or being reset to it.`,
    });
  }

  static async #first(
    this: void,
    db: QueryCtx["db"],
    table: Cleared,
  ): Promise<(Doc<Cleared> & { _id: Id<Cleared> }) | null> {
    if (table === "rendered")
      return await db
        .query("rendered")
        .withIndex("by_ref_and_part", (q) => q.gte("ref", ""))
        .first();
    return await db.query(table).first();
  }
}
