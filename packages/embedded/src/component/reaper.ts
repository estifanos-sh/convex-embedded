import type { TableNamesInDataModel } from "convex/server";

import type { internal } from "./_generated/api";
import { Reference } from "../lib/reference";
import { Meter } from "./meter";
import type { Work } from "./pass";
import type { DataModel, Doc, Id, MutationCtx } from "./server";
import type { Gone, Retained, Staged } from "../../../../docs/spec/sync/keys.yaml";

// docs/spec/runtime/modules.yaml, References
const REAP = Reference.encode<typeof internal.keyrings.reap>("keyrings:reap");
/** {@link Retained} */
const STEP = 2048;

type Table = TableNamesInDataModel<DataModel>;

/** {@link Retained}, {@link Staged}, {@link Gone} */
export class Reaper {
  constructor(private readonly ctx: MutationCtx) {}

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

  /** {@link Retained} */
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

  /** {@link Retained} */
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

  /** {@link Retained} */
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

  /** {@link Gone} */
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
    for await (const account of db
      .query("accounts")
      .withIndex("by_keyring", (q) => q.eq("keyring", keyring)))
      await db.delete("accounts", account._id);
    await db.delete("keyrings", keyring);
    return left - 1;
  }

  async #delete<T extends Table>(
    table: T,
    rows: Array<{ _id: Id<T> }>,
    budget: number,
  ): Promise<number> {
    for (const row of rows) await this.ctx.db.delete(table, row._id);
    return rows.length === budget ? 0 : budget - rows.length;
  }
}
