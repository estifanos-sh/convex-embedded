import type { TableNamesInDataModel } from "convex/server";

import type { internal } from "./_generated/api";
import { Reference } from "../lib/reference";
import { Meter } from "./meter";
import type { Work } from "./pass";
import type { DataModel, Doc, Id, MutationCtx } from "./server";
import type { Gone, Retained, Staged } from "../../../../docs/spec/sync/keys.yaml";

// By name rather than through `internal`, as `pass.ts` starts its steps.
const REAP = Reference.encode<typeof internal.keyrings.reap>("keyrings:reap");
/** The rows one step deletes: each delete one of a transaction's index ranges. */
const STEP = 2048;

type Table = TableNamesInDataModel<DataModel>;

/**
 * The reap pass of one keyring ({@link Retained}): a `Key` supersedes the generation before it
 * and reaps every other live staging, and a `Remove` taints a staging it reaches ({@link Staged});
 * each step deletes at most `STEP` rows of what they left, a superseded generation's wraps but
 * those whose recipient its `Key` filed, a reaped or tainted staging's wraps, the staged
 * `Remove`s of every run of a staging its `Key` did not take, and of a live one's earlier runs, or every row of a root another's
 * first `Key` outran ({@link Gone}), and starts the next step until none is left. A keyed generation's filed
 * wraps are kept, for a device verifying the log from its root. Steps of one keyring started
 * twice delete what the first left, nothing twice.
 */
export class Reaper {
  constructor(private readonly ctx: MutationCtx) {}

  /** Starts a step of `keyring`'s pass. */
  async start(keyring: Id<"keyrings">): Promise<void> {
    await this.ctx.scheduler.runAfter(0, REAP, { keyring });
  }

  /** {@link Gone} */
  async gone(table: string, row: string): Promise<void> {
    for await (const head of this.ctx.db
      .query("keyrings")
      .withIndex("by_table_and_row_and_status", (q) => q.eq("table", table).eq("row", row))) {
      if (head.status.kind !== "reaped")
        await this.ctx.db.patch("keyrings", head._id, { status: { kind: "reaped" } });
      await this.start(head._id);
    }
  }

  /** {@link Gone} */
  async pass(work: Work): Promise<Work> {
    if (work.pass !== "collect") return work;
    const meter = new Meter(this.ctx);
    for (let at = work.gone ?? 0; at < work.rows.length; at += 1) {
      if (await meter.spent()) return { ...work, gone: at };
      const row = work.rows[at];
      if (row !== undefined) await this.gone(row.table, row.rowId);
    }
    return { ...work, gone: work.rows.length };
  }

  /** One step: deletes at most `STEP` rows, then starts the next while any is left. */
  async step(keyring: Id<"keyrings">): Promise<void> {
    const head = await this.ctx.db.get("keyrings", keyring);
    if (head === null) return;
    let left = STEP;
    if (head.status.kind === "reaped") left = await this.#drop(head, left);
    for (const state of ["superseded", "reaped", "tainted"] as const) {
      if (left === 0) break;
      const stagings = await this.ctx.db
        .query("stagings")
        .withIndex("by_keyring_and_state", (q) => q.eq("keyring", keyring).eq("state", state))
        .take(left);
      for (const staging of stagings) {
        if (left === 0) break;
        left = await this.#staging(staging, left);
      }
    }
    if (left > 0) {
      const lives = await this.ctx.db
        .query("stagings")
        .withIndex("by_keyring_and_state", (q) => q.eq("keyring", keyring).eq("state", "live"))
        .collect();
      for (const staging of lives) {
        if (left === 0) break;
        left = await this.#stale(staging, left);
      }
    }
    if (left === 0) await this.start(keyring);
  }

  /** The staged `Remove`s of the runs a live staging has restarted past, never its current run. */
  async #stale(staging: Doc<"stagings">, budget: number): Promise<number> {
    const { keyring, key, run } = staging;
    return await this.#delete(
      "entries",
      await this.ctx.db
        .query("entries")
        .withIndex("by_keyring_and_staged_and_run", (q) =>
          q.eq("keyring", keyring).eq("staged", key).lt("run", run),
        )
        .take(budget),
      budget,
    );
  }

  /**
   * A staging's wraps, but if it was keyed those its `Key` filed, and the staged `Remove`s of
   * every run but the one its `Key` took, then the staging itself.
   */
  async #staging(staging: Doc<"stagings">, budget: number): Promise<number> {
    const { keyring, key } = staging;
    const db = this.ctx.db;
    const keyed = staging.state === "superseded";
    let left = await this.#delete(
      "wraps",
      keyed
        ? await db
            .query("wraps")
            .withIndex("by_keyring_and_key_and_filed_and_member", (q) =>
              q.eq("keyring", keyring).eq("key", key).eq("filed", undefined),
            )
            .take(budget)
        : await db
            .query("wraps")
            .withIndex("by_keyring_and_key_and_member", (q) =>
              q.eq("keyring", keyring).eq("key", key),
            )
            .take(budget),
      budget,
    );
    const taken = keyed
      ? (
          await db
            .query("entries")
            .withIndex("by_keyring_and_key", (q) => q.eq("keyring", keyring).eq("key", key))
            .first()
        )?.run
      : undefined;
    if (left > 0)
      left = await this.#delete(
        "entries",
        await db
          .query("entries")
          .withIndex("by_keyring_and_staged_and_run", (q) =>
            taken === undefined
              ? q.eq("keyring", keyring).eq("staged", key)
              : q.eq("keyring", keyring).eq("staged", key).lt("run", taken),
          )
          .take(left),
        left,
      );
    if (left > 0 && taken !== undefined)
      left = await this.#delete(
        "entries",
        await db
          .query("entries")
          .withIndex("by_keyring_and_staged_and_run", (q) =>
            q.eq("keyring", keyring).eq("staged", key).gt("run", taken),
          )
          .take(left),
        left,
      );
    if (left === 0) return 0;
    await db.delete("stagings", staging._id);
    return left - 1;
  }

  /** Every row of a root another root's first `Key` outran, then the root itself; {@link Gone} */
  async #drop(head: Doc<"keyrings">, budget: number): Promise<number> {
    const keyring = head._id;
    const db = this.ctx.db;
    let left = budget;
    left = await this.#delete(
      "entries",
      await db
        .query("entries")
        .withIndex("by_keyring_and_at", (q) => q.eq("keyring", keyring))
        .take(left),
      left,
    );
    if (left > 0)
      left = await this.#delete(
        "seats",
        await db
          .query("seats")
          .withIndex("by_keyring_and_member", (q) => q.eq("keyring", keyring))
          .take(left),
        left,
      );
    if (left > 0)
      left = await this.#delete(
        "wraps",
        await db
          .query("wraps")
          .withIndex("by_keyring_and_key_and_member", (q) => q.eq("keyring", keyring))
          .take(left),
        left,
      );
    if (left > 0)
      left = await this.#delete(
        "senders",
        await db
          .query("senders")
          .withIndex("by_keyring_and_key_and_sender", (q) => q.eq("keyring", keyring))
          .take(left),
        left,
      );
    if (left > 0)
      left = await this.#delete(
        "invites",
        await db
          .query("invites")
          .withIndex("by_keyring_and_invite", (q) => q.eq("keyring", keyring))
          .take(left),
        left,
      );
    if (left > 0)
      left = await this.#delete(
        "stagings",
        await db
          .query("stagings")
          .withIndex("by_keyring_and_key", (q) => q.eq("keyring", keyring))
          .take(left),
        left,
      );
    if (left === 0) return 0;
    await db.delete("keyrings", keyring);
    return left - 1;
  }

  /** Deletes `rows`, a page of at most `budget`, answering what of the budget is left. */
  async #delete<T extends Table>(
    table: T,
    rows: Array<{ _id: Id<T> }>,
    budget: number,
  ): Promise<number> {
    for (const row of rows) await this.ctx.db.delete(table, row._id);
    return rows.length === budget ? 0 : budget - rows.length;
  }
}
