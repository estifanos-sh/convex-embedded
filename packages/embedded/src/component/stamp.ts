import { ConvexError, type GenericId } from "convex/values";
import type { DefaultFunctionArgs, FunctionHandle } from "convex/server";

import {
  CURRENT_WIRE_CONTRACT_ID,
  EMBEDDED_PROTOCOL_MISMATCH,
  stateRefused,
} from "../contract/wire";
import { Hex } from "../lib/digest";
import { internal } from "./_generated/api";
import type { Handles } from "./handles";
import type { ContractStatus, Resume, SliceStatus } from "./stamped";
import { Secret } from "./sequenced/secret";
import type { Doc, Id, MutationCtx, QueryCtx } from "./server";
import type {
  Adopted,
  Detected,
  Epoch,
  Folded,
  Hosted,
  Ids,
  Job,
  Minted,
  Pushed,
  Stamp as StampLaw,
} from "../../../../docs/spec/sync/reset.md";
import type { Sealed } from "../../../../docs/spec/sync/pages.yaml";

/** {@link Folded}: the settle a slice waits on, of the row of a field the sequenced log holds, or
 * of one held as chunks, by its row and name. */
export type Waited =
  | { readonly kind: "logged"; readonly table: string; readonly rowId: string }
  | {
      readonly kind: "chunked";
      readonly table: string;
      readonly rowId: string;
      readonly name: string;
    };

const HANDLE = "function://";

export const CLEARED = [
  "fieldControl",
  "rowControls",
  "fieldFences",
  "fieldLive",
  "fieldRendered",
  "fieldRoots",
  "fieldLists",
  "fieldSeeds",
  "fieldSeeded",
  "fieldReached",
  "fieldKeys",
  "fieldIds",
  "fieldMoves",
  "fieldNodes",
  "fieldPages",
  "fieldLog",
  "chunkHeads",
  "chunkBodies",
  "chunkMaps",
  "chunkNames",
  "chunkRows",
  "chunkMarkers",
  "chunkHosted",
  "chunkAdoptions",
  "admissions",
  "receipts",
  "ancestry",
  "uploads",
  "passes",
] as const;

/**
 * Where the component's state stands against the wire contract this build speaks
 * ({@link StampLaw}): written under it (or none held at all), being reset to it, or
 * written under another (or before any contract was stamped) with no reset begun.
 */
export type Stance = "current" | "resetting" | "stale";

/**
 * The wire contract the component's state was written under (`contracts`, one row): a release
 * that rotates the contract finds the row naming another, and every device's call that reads or
 * writes the component's state is refused until a `reset` has cleared what the older contract
 * wrote (`Reset`). The row is read by every such call, so the reset's last slice, which makes it
 * current, is the event that runs every call refused meanwhile again.
 */
export class Stamp {
  constructor(private readonly db: QueryCtx["db"]) {}

  /** The one `contracts` row: the stamp, the epoch, or neither before the first. */
  static async row(this: void, db: QueryCtx["db"]): Promise<Doc<"contracts"> | null> {
    return await db.query("contracts").first();
  }

  /** The standing; a component holding no state is current under any stamp, or none. */
  async read(): Promise<Stance> {
    const row = await Stamp.row(this.db);
    if (row?.status.kind === "reset") return "resetting";
    if (Stamp.#current(row)) return "current";
    return (await Stamp.empty(this.db)) ? "current" : "stale";
  }

  /** {@link Detected}: a stamp naming this contract and the epoch it began; one naming none, an
   * operator's import of a row no stamp wrote, is of no state of this contract ({@link Epoch}). */
  static #current(this: void, row: Doc<"contracts"> | null): boolean {
    return row?.wire === CURRENT_WIRE_CONTRACT_ID && row.status.kind === "begun";
  }

  /** The stamp and the latest epoch as one value: two reads answer it alike only when no reset or
   * rotation came between them. */
  async version(): Promise<string> {
    return Stamp.#version(await Stamp.row(this.db));
  }

  /** Whether the state stands as it did where {@link version} read `stamp`: no reset or rotation
   * came between, the first stamp continuing the state before it ({@link Adopted}). */
  async since(stamp: string): Promise<boolean> {
    const row = await Stamp.row(this.db);
    const version = Stamp.#version(row);
    return version === stamp || (stamp === Stamp.#version(null) && Stamp.#first(row));
  }

  static #version(this: void, row: Doc<"contracts"> | null): string {
    return [
      row?.wire ?? "",
      row?.status.kind === "reset" ? "resetting" : "",
      Stamp.#epoch(row) ?? "",
    ].join("\u0000");
  }

  /** {@link Epoch} */
  static #epoch(this: void, row: Doc<"contracts"> | null): string | undefined {
    return row === null || row.status.kind === "unbegun" ? undefined : row.status.epoch;
  }

  /** {@link Adopted} */
  static #first(this: void, row: Doc<"contracts"> | null): boolean {
    return row?.status.kind === "begun" && row.status.first;
  }

  /** Refuses a call unless the state is current: nothing is read across contracts. */
  async ensure(): Promise<void> {
    if ((await this.read()) !== "current") throw stateRefused();
  }

  /**
   * A mutation's {@link ensure}, which stamps a component holding no state current; `row` the
   * `contracts` row its transaction read already.
   */
  static async admit(this: void, ctx: MutationCtx, read?: Doc<"contracts"> | null): Promise<void> {
    const row = read === undefined ? await Stamp.row(ctx.db) : read;
    if (Stamp.#current(row)) return;
    if (row?.status.kind === "reset" || !(await Stamp.empty(ctx.db))) throw stateRefused();
    await Stamp.#stamp(ctx, false);
  }

  /** {@link Hosted}: whether the state stands to write, a reset begun or a stamp made first;
   * `handles` the application's mutations the reset schedules ({@link Minted}, {@link Folded}). */
  static async stands(this: void, ctx: MutationCtx, handles?: Handles): Promise<boolean> {
    const row = await Stamp.row(ctx.db);
    if (row?.status.kind === "reset") {
      await Stamp.#hand(ctx, handles);
      return false;
    }
    if (Stamp.#current(row)) return true;
    await Stamp.begin(ctx, handles);
    return (await new Stamp(ctx.db).read()) === "current";
  }

  /**
   * The state's epoch, begun by its first stamp or the latest reset, so a device holding what
   * another epoch replicated, of this deployment or another, knows its store is not of this state
   * ({@link Epoch}); `first` while no reset began one ({@link Adopted}). `null` before the first
   * stamp.
   */
  async epoch(): Promise<{ id: string; first: boolean } | null> {
    const row = await Stamp.row(this.db);
    const id = Stamp.#epoch(row);
    return id === undefined ? null : { id, first: Stamp.#first(row) };
  }

  /**
   * Refuses a push naming another epoch than the state is at ({@link Pushed}); one naming none is
   * of a store that read the state before its first stamp, which the first epoch continues and a
   * reset ends ({@link Adopted}). Read in the transaction of the push's write, before its stamp:
   * `row` is the `contracts` row it read.
   */
  static pushed(this: void, row: Doc<"contracts"> | null, epoch: string | null): void {
    const held = Stamp.#epoch(row);
    const refused = epoch === null ? held !== undefined && !Stamp.#first(row) : epoch !== held;
    if (refused)
      throw new ConvexError({
        code: EMBEDDED_PROTOCOL_MISMATCH,
        expected: [CURRENT_WIRE_CONTRACT_ID],
        message: "The push names another epoch of the deployment's embedded state than it holds.",
      });
  }

  /**
   * Begins the reset of state of another contract, unless it runs or the state is current: a
   * component holding no such state is stamped at once, with nothing to clear. The reset's end
   * begins the state's next epoch ({@link ended}).
   */
  static async begin(this: void, ctx: MutationCtx, handles?: Handles): Promise<void> {
    const standing = await new Stamp(ctx.db).read();
    if (standing !== "current") await Stamp.#hand(ctx, handles);
    if (standing === "resetting") return;
    await Stamp.#stamp(ctx, standing === "stale");
    if (standing === "stale") await Stamp.start(ctx);
  }

  /** {@link Minted}, {@link Folded}: `handles` kept on the `contracts` row, where it names others
   * or none, and a stalled reset revived under them: every call that hands them is an event a
   * stalled step waits on, a step or a waited settle that failed or ended unfolded, or one a reset
   * begun with no handle could not schedule. */
  static async #hand(this: void, ctx: MutationCtx, handles: Handles | undefined): Promise<void> {
    const row = await Stamp.row(ctx.db);
    const kept = row?.handles;
    if (
      handles !== undefined &&
      row !== null &&
      (kept?.remint !== handles.remint || kept.run !== handles.run)
    )
      await ctx.db.patch("contracts", row._id, { handles });
    await Stamp.revive(ctx);
  }

  /**
   * The reset's end: the stamp current under the state's next epoch, whatever began the reset,
   * an operator's import of the stamp naming no epoch or the one before among them ({@link Epoch}).
   */
  static async ended(this: void, ctx: MutationCtx, stamp: Id<"contracts">): Promise<void> {
    await ctx.db.patch("contracts", stamp, { status: Stamp.#begun(false) });
  }

  static async empty(this: void, db: QueryCtx["db"]): Promise<boolean> {
    for (const table of CLEARED) if ((await db.query(table).first()) !== null) return false;
    return true;
  }

  /** {@link Job}: the next slice, which resumes at `resume`, or where a reset begins; once the
   * state is cleared, the application's step minting its rows again, none while no mutation of the
   * application's is handed for it ({@link Minted}). */
  static async start(this: void, ctx: MutationCtx, resume?: Resume): Promise<void> {
    const row = await Stamp.row(ctx.db);
    if (row === null) return;
    const held = await ctx.db.query("slices").first();
    const slice = (held?.stamp === row._id ? held.slice : 0) + 1;
    const remint =
      resume?.kind === "remint" ? Stamp.#handle<{ slice: number }>(row.handles?.remint) : undefined;
    if (resume?.kind === "remint" && remint === undefined) {
      if (held !== null) await ctx.db.patch("slices", held._id, { status: resume });
      return;
    }
    const job =
      remint === undefined
        ? await ctx.scheduler.runAfter(0, internal.steps.reset, { stamp: row._id, slice })
        : await ctx.scheduler.runAfter(0, remint, { slice });
    const named = { stamp: row._id, job, slice, status: resume ?? { kind: "begun" as const } };
    if (held === null) await ctx.db.insert("slices", named);
    else await ctx.db.replace("slices", held._id, named);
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
   * {@link Folded}: the slice stopped at `resume`, a row of `field` no settle folded yet, waiting
   * on that field's fold: `waited`'s settle scheduled through the application's handle and named
   * beside the stamp as the job the reset runs next, whose fold's commit schedules the next slice;
   * none while no handle is held, the slice's own job then named, which ends, so the reset reads
   * stalled until a call hands one.
   */
  static async park(
    this: void,
    ctx: MutationCtx,
    resume: Extract<Resume, { kind: "read" }>,
    field: string,
    waited: Waited,
  ): Promise<void> {
    const row = await Stamp.row(ctx.db);
    const held = await ctx.db.query("slices").first();
    if (row === null || held === null) return;
    const job = await Stamp.#settle(ctx, row.handles, waited);
    const status = { ...resume, kind: "parked" as const, field };
    await ctx.db.patch("slices", held._id, { status, job: job ?? held.job });
  }

  /** {@link Folded} */
  static resume(this: void, status: SliceStatus): Resume | undefined {
    switch (status.kind) {
      case "begun":
        return undefined;
      case "parked":
        return {
          kind: "read",
          table: status.table,
          after: status.after,
          ...(status.index === undefined ? {} : { index: status.index }),
        };
      default:
        return status;
    }
  }

  /** {@link park}: `field`'s settle scheduled through `handles`, none where none is held. */
  static async #settle(
    this: void,
    ctx: MutationCtx,
    handles: Handles | undefined,
    waited: Waited,
  ): Promise<GenericId<"_scheduled_functions"> | undefined> {
    const run = Stamp.#handle<{ table: string; rowId: string }>(handles?.run);
    const { table, rowId } = waited;
    return run === undefined ? undefined : await ctx.scheduler.runAfter(0, run, { table, rowId });
  }

  /**
   * Whether the reset runs with no job to run next: the slice or step named beside the stamp, or
   * the settle a slice waiting on a field's fold scheduled ({@link park}), failed, was canceled,
   * ended, or is gone. A query reading it is run again when that job's state moves. The job is the
   * component's own, the application's step and settle included: Convex records a job in the
   * namespace of the component that schedules it, whatever function a handle names (convex-backend
   * `crates/isolate/src/environment/udf/async_syscall.rs`, `schedule`,
   * `VirtualSchedulerModel::new(tx, scheduling_component.into())`, and
   * `crates/application/src/scheduled_jobs/mod.rs`, the job's state moved in the namespace of its
   * id's table, at da91c8a8).
   */
  static async stalled(this: void, db: QueryCtx["db"]): Promise<boolean> {
    const row = await Stamp.row(db);
    if (row?.status.kind !== "reset") return false;
    const progress = await Stamp.progress(db, row._id);
    const job = progress === null ? null : await db.system.get(progress.job);
    return job === null || (job.state.kind !== "pending" && job.state.kind !== "inProgress");
  }

  /** A stalled reset's next slice, resuming where the stalled one would have: a slice of a stamp
   * since written again names another reset's place, so the revived one begins ({@link Job}). */
  static async revive(this: void, ctx: MutationCtx): Promise<void> {
    if (!(await Stamp.stalled(ctx.db))) return;
    const row = await Stamp.row(ctx.db);
    const progress = row === null ? null : await Stamp.progress(ctx.db, row._id);
    await Stamp.start(ctx, progress === null ? undefined : Stamp.resume(progress.status));
  }

  /** {@link Ids}: where the application's rows are minted again from by its step `slice`, once
   * the state is cleared; none before, with no reset running, or for a step no longer named. */
  static async reminting(
    this: void,
    db: QueryCtx["db"],
    slice?: number,
  ): Promise<Extract<Resume, { kind: "remint" }> | undefined> {
    const row = await Stamp.row(db);
    if (row?.status.kind !== "reset") return undefined;
    const progress = await Stamp.progress(db, row._id);
    if (progress?.status.kind !== "remint") return undefined;
    return slice === undefined || progress.slice === slice ? progress.status : undefined;
  }

  /** {@link Minted}, {@link Folded}: the application's handle as the scheduler takes it. */
  static #handle<Args extends DefaultFunctionArgs>(
    this: void,
    handle: string | undefined,
  ): FunctionHandle<"mutation", Args> | undefined {
    return handle !== undefined && Stamp.#handed<Args>(handle) ? handle : undefined;
  }

  /** The handle `createFunctionHandle` gave the application, which `contracts` keeps as text
   * (convex-js `server/components/paths.ts`, `isFunctionHandle`). */
  static #handed<Args extends DefaultFunctionArgs>(
    this: void,
    handle: string,
  ): handle is FunctionHandle<"mutation", Args> {
    return handle.startsWith(HANDLE) && handle.length > HANDLE.length;
  }

  /**
   * Writes the stamp naming this contract, unless it does with the same `resetting`; a stamp
   * saying no reset runs on state with no epoch begins its first. Every stamp makes the secret
   * where none is held ({@link Sealed}).
   */
  static async #stamp(this: void, ctx: MutationCtx, resetting: boolean): Promise<void> {
    await Secret.open(ctx.db);
    const row = await Stamp.row(ctx.db);
    const epoch = Stamp.#epoch(row);
    const begins = !resetting && epoch === undefined;
    if (
      row?.wire === CURRENT_WIRE_CONTRACT_ID &&
      (row.status.kind === "reset") === resetting &&
      !begins
    )
      return;
    const status: ContractStatus = resetting
      ? { kind: "reset", ...(epoch === undefined ? {} : { epoch }) }
      : epoch === undefined
        ? Stamp.#begun(true)
        : { kind: "begun", epoch, first: Stamp.#first(row) };
    const stamp = { wire: CURRENT_WIRE_CONTRACT_ID, status };
    if (row === null) await ctx.db.insert("contracts", stamp);
    else await ctx.db.patch("contracts", row._id, stamp);
  }

  /**
   * Begins the state's next epoch on the `contracts` row, a row naming no stamp yet where none is
   * held ({@link Epoch}): never the first, whatever the row named before, since a rotation began it
   * ({@link Adopted}).
   */
  static async next(this: void, ctx: MutationCtx): Promise<void> {
    const row = await Stamp.row(ctx.db);
    const begun = Stamp.#begun(false);
    const status: ContractStatus =
      row?.status.kind === "reset" ? { kind: "reset", epoch: begun.epoch } : begun;
    if (row === null) await ctx.db.insert("contracts", { wire: "", status });
    else await ctx.db.patch("contracts", row._id, { status });
  }

  /** {@link Epoch}: an id drawn at random. */
  static #begun(this: void, first: boolean): Extract<ContractStatus, { kind: "begun" }> {
    return { kind: "begun", epoch: Hex.encode(crypto.getRandomValues(new Uint8Array(16))), first };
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
}
