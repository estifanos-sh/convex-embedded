import { ConvexError, type GenericId, v } from "convex/values";
import type { DefaultFunctionArgs, FunctionHandle } from "convex/server";

import {
  CURRENT_WIRE_CONTRACT_ID,
  EMBEDDED_PROTOCOL_MISMATCH,
  stateRefused,
} from "../contract/wire";
import { Hex } from "../lib/digest";
import { internal } from "./_generated/api";
import type { Handles } from "./handles";
import {
  type ContractStatus,
  contractStatusValidator,
  type Resume,
  type SliceStatus,
} from "./stamped";
import { Secret } from "./sequenced/secret";
import type { Doc, Id, MutationCtx, QueryCtx } from "./server";
import type {
  Adopted,
  Current,
  Detected,
  Epoch,
  Folded,
  Hosted,
  Ids,
  Job,
  Kept,
  Minted,
  Namespaced,
  Pushed,
  Refused,
  Stamp as StampLaw,
} from "../../../../docs/spec/sync/reset.md";
import type { Sealed } from "../../../../docs/spec/sync/pages.yaml";

/** {@link Folded} */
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
  "uploads",
  "passes",
] as const;

/** {@link Kept} */
export const SCRUBBED = ["admissions", "receipts"] as const;

/** {@link StampLaw} */
export type Stance = "current" | "reset" | "stale";

/** {@link Pushed} */
export type Stood = Pick<Doc<"contracts">, "wire" | "status" | "secret"> | null;

/** {@link Pushed} */
export const stoodValidator = () =>
  v.union(
    v.null(),
    v.object({
      wire: v.string(),
      status: contractStatusValidator(),
      secret: v.optional(v.bytes()),
    }),
  );

/** {@link StampLaw} */
export class Stamp {
  constructor(private readonly db: QueryCtx["db"]) {}

  static async row(this: void, db: QueryCtx["db"]): Promise<Doc<"contracts"> | null> {
    return await db.query("contracts").first();
  }

  /** {@link Current} */
  async read(): Promise<Stance> {
    const row = await Stamp.row(this.db);
    if (row?.status.kind === "reset") return "reset";
    if (Stamp.current(row)) return "current";
    return (await Stamp.empty(this.db, row)) ? "current" : "stale";
  }

  /** {@link Detected}, {@link Epoch}, {@link Pushed} */
  static current(this: void, row: Stood): boolean {
    return row?.wire === CURRENT_WIRE_CONTRACT_ID && row.status.kind === "begun";
  }

  /** {@link Adopted} */
  async since(stamp: string): Promise<boolean> {
    const row = await Stamp.row(this.db);
    const version = Stamp.#version(row);
    return version === stamp || (stamp === Stamp.#version(null) && Stamp.#first(row));
  }

  static #version(this: void, row: Stood): string {
    return [
      row?.wire ?? "",
      row?.status.kind === "reset" ? "reset" : "",
      Stamp.#epoch(row) ?? "",
    ].join("\u0000");
  }

  /** {@link Epoch} */
  static #epoch(this: void, row: Stood): string | undefined {
    return row === null || row.status.kind === "unbegun" ? undefined : row.status.epoch;
  }

  /** {@link Adopted} */
  static #first(this: void, row: Stood): boolean {
    return row?.status.kind === "begun" && row.status.first;
  }

  /** {@link Refused} */
  async ensure(): Promise<void> {
    if ((await this.read()) !== "current") throw stateRefused();
  }

  /** {@link Current} */
  static async admit(this: void, ctx: MutationCtx, read?: Doc<"contracts"> | null): Promise<void> {
    const row = read === undefined ? await Stamp.row(ctx.db) : read;
    if (Stamp.current(row)) return;
    if (row?.status.kind === "reset" || !(await Stamp.empty(ctx.db, row))) throw stateRefused();
    await Stamp.#stamp(ctx, false);
  }

  /** {@link Pushed}, {@link Epoch} */
  static async admitted(this: void, ctx: MutationCtx, epoch: string | null): Promise<void> {
    const row = await Stamp.row(ctx.db);
    Stamp.pushed(row, epoch);
    await Stamp.admit(ctx, row);
  }

  /** {@link Hosted}, {@link Minted}, {@link Folded} */
  static async stands(this: void, ctx: MutationCtx, handles?: Handles): Promise<boolean> {
    const row = await Stamp.row(ctx.db);
    if (row?.status.kind === "reset") {
      await Stamp.#hand(ctx, handles);
      return false;
    }
    if (Stamp.current(row)) return true;
    await Stamp.begin(ctx, handles);
    return (await new Stamp(ctx.db).read()) === "current";
  }

  /** {@link Epoch}, {@link Adopted} */
  async epoch(): Promise<{ id: string; first: boolean } | null> {
    const row = await Stamp.row(this.db);
    const id = Stamp.#epoch(row);
    return id === undefined ? null : { id, first: Stamp.#first(row) };
  }

  /** {@link Pushed}, {@link Adopted} */
  static pushed(this: void, row: Stood, epoch: string | null): void {
    const held = Stamp.#epoch(row);
    const refused = epoch === null ? held !== undefined && !Stamp.#first(row) : epoch !== held;
    if (refused)
      throw new ConvexError({
        code: EMBEDDED_PROTOCOL_MISMATCH,
        expected: [CURRENT_WIRE_CONTRACT_ID],
        message: "The push names another epoch of the deployment's embedded state than it holds.",
      });
  }

  /** {@link Current}, {@link Epoch} */
  static async begin(this: void, ctx: MutationCtx, handles?: Handles): Promise<void> {
    const standing = await new Stamp(ctx.db).read();
    if (standing !== "current") await Stamp.#hand(ctx, handles);
    if (standing === "reset") return;
    await Stamp.#stamp(ctx, standing === "stale");
    if (standing === "stale") await Stamp.start(ctx);
  }

  /** {@link Minted}, {@link Folded} */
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

  /** {@link Epoch} */
  static async ended(this: void, ctx: MutationCtx, stamp: Id<"contracts">): Promise<void> {
    await ctx.db.patch("contracts", stamp, { status: Stamp.#begun(false) });
  }

  /** {@link Kept} */
  static async empty(
    this: void,
    db: QueryCtx["db"],
    row: Doc<"contracts"> | null,
  ): Promise<boolean> {
    for (const table of CLEARED) if ((await db.query(table).first()) !== null) return false;
    return row === null || (await db.query("keyrings").first()) === null;
  }

  /** {@link Job}, {@link Minted} */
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

  /** {@link Folded}, {@link Job} */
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

  /** {@link Folded} */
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

  /** {@link Namespaced}, {@link Job} */
  static async stalled(this: void, db: QueryCtx["db"]): Promise<boolean> {
    const row = await Stamp.row(db);
    if (row?.status.kind !== "reset") return false;
    const progress = await Stamp.progress(db, row._id);
    const job = progress === null ? null : await db.system.get(progress.job);
    return job === null || (job.state.kind !== "pending" && job.state.kind !== "inProgress");
  }

  /** {@link Job} */
  static async revive(this: void, ctx: MutationCtx): Promise<void> {
    if (!(await Stamp.stalled(ctx.db))) return;
    const row = await Stamp.row(ctx.db);
    const progress = row === null ? null : await Stamp.progress(ctx.db, row._id);
    await Stamp.start(ctx, progress === null ? undefined : Stamp.resume(progress.status));
  }

  /** {@link Ids} */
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

  /** {@link Minted}, {@link Folded} */
  static #handle<Args extends DefaultFunctionArgs>(
    this: void,
    handle: string | undefined,
  ): FunctionHandle<"mutation", Args> | undefined {
    return handle !== undefined && Stamp.#handed<Args>(handle) ? handle : undefined;
  }

  /** {@link Minted} */
  static #handed<Args extends DefaultFunctionArgs>(
    this: void,
    handle: string,
  ): handle is FunctionHandle<"mutation", Args> {
    return handle.startsWith(HANDLE) && handle.length > HANDLE.length;
  }

  /** {@link Sealed} */
  static async #stamp(this: void, ctx: MutationCtx, resetting: boolean): Promise<void> {
    const row = await Stamp.row(ctx.db);
    const epoch = Stamp.#epoch(row);
    const begins = !resetting && epoch === undefined;
    if (
      row?.wire === CURRENT_WIRE_CONTRACT_ID &&
      row.secret !== undefined &&
      (row.status.kind === "reset") === resetting &&
      !begins
    )
      return;
    const status: ContractStatus = resetting
      ? { kind: "reset", ...(epoch === undefined ? {} : { epoch }) }
      : epoch === undefined
        ? Stamp.#begun(true)
        : { kind: "begun", epoch, first: Stamp.#first(row) };
    const stamp = {
      wire: CURRENT_WIRE_CONTRACT_ID,
      status,
      secret: row?.secret ?? Secret.mint().buffer,
    };
    if (row === null) await ctx.db.insert("contracts", stamp);
    else await ctx.db.patch("contracts", row._id, stamp);
  }

  /** {@link Epoch}, {@link Adopted} */
  static async next(this: void, ctx: MutationCtx): Promise<void> {
    const row = await Stamp.row(ctx.db);
    const begun = Stamp.#begun(false);
    const status: ContractStatus =
      row?.status.kind === "reset" ? { kind: "reset", epoch: begun.epoch } : begun;
    if (row === null) await ctx.db.insert("contracts", { wire: "", status });
    else await ctx.db.patch("contracts", row._id, { status });
  }

  /** {@link Epoch} */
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
