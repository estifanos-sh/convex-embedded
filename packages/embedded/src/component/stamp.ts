import { ConvexError } from "convex/values";

import { CURRENT_WIRE_CONTRACT_ID, EMBEDDED_PROTOCOL_MISMATCH } from "../contract/wire";
import { type Declared, Reset } from "./reset";
import type { Handles } from "./sequenced/handles";
import type { MutationCtx, QueryCtx } from "./server";
import type { Adopted, Epoch, Stamp as StampLaw } from "../../../../docs/spec/sync/reset.md";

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
    return (await Reset.empty(this.db)) ? "current" : "stale";
  }

  /** Refuses a call unless the state is current: nothing is read across contracts. */
  async ensure(): Promise<void> {
    if ((await this.read()) !== "current") throw Stamp.#refused();
  }

  /** A mutation's {@link ensure}, which stamps a component holding no state current. */
  static async admit(this: void, ctx: MutationCtx): Promise<void> {
    const row = await ctx.db.query("contracts").first();
    if (row?.resetting !== true && row?.wire === CURRENT_WIRE_CONTRACT_ID) return;
    if (row?.resetting === true || !(await Reset.empty(ctx.db))) throw Stamp.#refused();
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
    await Reset.start(ctx, handles, declared);
  }

  /**
   * Writes the stamp naming this contract, unless it does with the same `resetting`; a stamp
   * saying no reset runs on state with no epoch begins its first.
   */
  static async #stamp(this: void, ctx: MutationCtx, resetting: boolean): Promise<void> {
    if (!resetting && (await ctx.db.query("epochs").first()) === null)
      await ctx.db.insert("epochs", {});
    const row = await ctx.db.query("contracts").first();
    if (row?.wire === CURRENT_WIRE_CONTRACT_ID && row.resetting === resetting) return;
    const stamp = { wire: CURRENT_WIRE_CONTRACT_ID, resetting };
    if (row === null) await ctx.db.insert("contracts", stamp);
    else await ctx.db.replace("contracts", row._id, stamp);
  }

  static #refused(this: void): ConvexError<{ code: string; expected: string[]; message: string }> {
    return new ConvexError({
      code: EMBEDDED_PROTOCOL_MISMATCH,
      expected: [CURRENT_WIRE_CONTRACT_ID],
      message: `The deployment's embedded state is written under another wire contract than ${CURRENT_WIRE_CONTRACT_ID}, or being reset to it.`,
    });
  }
}
