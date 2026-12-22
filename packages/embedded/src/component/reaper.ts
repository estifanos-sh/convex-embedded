import type { TableNamesInDataModel } from "convex/server";

import type { internal } from "./_generated/api";
import { Reference } from "../lib/reference";
import { Meter } from "./meter";
import { Standings } from "./standings";
import type { Work } from "./pass";
import type { DataModel, Doc, Id, MutationCtx } from "./server";
import type { Gone, Retained, Staged } from "../../../../docs/spec/sync/keys.yaml";

// docs/spec/runtime/modules.yaml, References
const REAP = Reference.encode<typeof internal.keyrings.reap>("keyrings:reap");

type Table = TableNamesInDataModel<DataModel>;

/** {@link Retained} */
type Swept =
  | { readonly kind: "done" }
  | { readonly kind: "spent"; readonly from: string | undefined };

/** {@link Retained}, {@link Staged}, {@link Gone} */
export class Reaper {
  readonly #meter: Meter;
  readonly #line = Meter.plus(Meter.STEP, Meter.LINE);

  constructor(private readonly ctx: MutationCtx) {
    this.#meter = new Meter(ctx);
  }

  async start(keyring: Id<"keyrings">, from?: string): Promise<void> {
    await this.ctx.scheduler.runAfter(0, REAP, {
      keyring,
      ...(from === undefined ? {} : { from }),
    });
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
    for (let at = work.gone ?? 0; at < work.rows.length; at += 1) {
      if (await this.#spent()) return { ...work, gone: at };
      const row = work.rows[at];
      if (row !== undefined) await this.gone(row.table, row.rowId);
    }
    return { ...work, gone: work.rows.length };
  }

  /** {@link Retained} */
  async step(keyring: Id<"keyrings">, from?: string): Promise<void> {
    const head = await this.ctx.db.get("keyrings", keyring);
    if (head === null) return;
    if (head.status.kind === "reaped") {
      if (await this.#drop(keyring)) await this.start(keyring);
      return;
    }
    const swept = await this.#sweep(keyring, from);
    if (swept.kind === "spent") await this.start(keyring, swept.from);
  }

  /** {@link Retained} */
  async #sweep(keyring: Id<"keyrings">, from: string | undefined): Promise<Swept> {
    for (const state of ["superseded", "reaped", "tainted"] as const)
      for await (const staging of this.ctx.db
        .query("stagings")
        .withIndex("by_keyring_and_state_and_device", (q) =>
          q.eq("keyring", keyring).eq("state", state),
        ))
        if (await this.#staging(staging)) return { kind: "spent", from };
    for await (const staging of this.ctx.db
      .query("stagings")
      .withIndex("by_keyring_and_state_and_device", (q) => {
        const live = q.eq("keyring", keyring).eq("state", "live");
        return from === undefined ? live : live.gte("device", from);
      }))
      if ((await this.#spent()) || (await this.#entries(staging, ["lt", staging.run])))
        return { kind: "spent", from: staging.device };
    return { kind: "done" };
  }

  /** {@link Retained} */
  async #entries(
    { keyring, key }: Doc<"stagings">,
    run: readonly ["lt" | "gt", number] | undefined,
  ): Promise<boolean> {
    const standings = new Standings(this.ctx);
    for await (const row of this.ctx.db
      .query("entries")
      .withIndex("by_keyring_and_staged_and_run", (q) => {
        const staged = q.eq("keyring", keyring).eq("staged", key);
        if (run === undefined) return staged;
        return run[0] === "lt" ? staged.lt("run", run[1]) : staged.gt("run", run[1]);
      })) {
      await this.ctx.db.delete("entries", row._id);
      await standings.prune(row);
      if (await this.#spent()) return true;
    }
    return false;
  }

  /** {@link Retained} */
  async #staging(staging: Doc<"stagings">): Promise<boolean> {
    const { keyring, key } = staging;
    const { db } = this.ctx;
    const keyed = staging.state === "superseded";
    const wraps = db.query("wraps");
    if (
      await this.#delete(
        "wraps",
        keyed
          ? wraps.withIndex("by_keyring_and_key_and_filed_and_member", (q) =>
              q.eq("keyring", keyring).eq("key", key).eq("filed", undefined),
            )
          : wraps.withIndex("by_keyring_and_key_and_member", (q) =>
              q.eq("keyring", keyring).eq("key", key),
            ),
      )
    )
      return true;
    const taken = keyed
      ? (
          await db
            .query("entries")
            .withIndex("by_keyring_and_key", (q) => q.eq("keyring", keyring).eq("key", key))
            .first()
        )?.run
      : undefined;
    if (await this.#entries(staging, taken === undefined ? undefined : ["lt", taken])) return true;
    if (taken !== undefined && (await this.#entries(staging, ["gt", taken]))) return true;
    await db.delete("stagings", staging._id);
    return await this.#spent();
  }

  /** {@link Gone} */
  async #drop(keyring: Id<"keyrings">): Promise<boolean> {
    const { db } = this.ctx;
    const spent =
      (await this.#delete(
        "entries",
        db.query("entries").withIndex("by_keyring_and_at", (q) => q.eq("keyring", keyring)),
      )) ||
      (await this.#delete(
        "standings",
        db.query("standings").withIndex("by_keyring_and_member", (q) => q.eq("keyring", keyring)),
      )) ||
      (await this.#delete(
        "seats",
        db.query("seats").withIndex("by_keyring_and_member", (q) => q.eq("keyring", keyring)),
      )) ||
      (await this.#delete(
        "wraps",
        db
          .query("wraps")
          .withIndex("by_keyring_and_key_and_member", (q) => q.eq("keyring", keyring)),
      )) ||
      (await this.#delete(
        "senders",
        db
          .query("senders")
          .withIndex("by_keyring_and_key_and_sender", (q) => q.eq("keyring", keyring)),
      )) ||
      (await this.#delete(
        "invites",
        db.query("invites").withIndex("by_keyring_and_invite", (q) => q.eq("keyring", keyring)),
      )) ||
      (await this.#delete(
        "stagings",
        db.query("stagings").withIndex("by_keyring_and_key", (q) => q.eq("keyring", keyring)),
      )) ||
      (await this.#delete(
        "accounts",
        db.query("accounts").withIndex("by_keyring", (q) => q.eq("keyring", keyring)),
      ));
    if (!spent) await db.delete("keyrings", keyring);
    return spent;
  }

  /** {@link Retained} */
  async #delete<T extends Table>(table: T, rows: AsyncIterable<{ _id: Id<T> }>): Promise<boolean> {
    for await (const row of rows) {
      await this.ctx.db.delete(table, row._id);
      if (await this.#spent()) return true;
    }
    return false;
  }

  async #spent(): Promise<boolean> {
    return (await this.#meter.shortfall(this.#line)) !== undefined;
  }
}
