import type { Infer } from "convex/values";

import { hostedError } from "../lib/error";
import type { internal } from "./_generated/api";
import { Reference } from "../lib/reference";
import { Blobs } from "./blob";
import { Arena } from "./merge/arena";
import { Effects } from "./merge/effect";
import { Fields } from "./merge/field";
import type { collectedValidator, retentionReasonValidator, sweptValidator } from "./model";
import type { Doc, Id, MutationCtx } from "./server";
import { read as readTime } from "./time";

// By name rather than through `internal`, whose value import is `convex/server`'s API proxy:
// a replica runs this module in the browser.
const COLLECT_PASS = Reference.make<typeof internal.protocol.collectPass>("protocol:collectPass");
const SWEEP_PASS = Reference.make<typeof internal.protocol.sweepPass>("protocol:sweepPass");

type Reason = Infer<typeof retentionReasonValidator>;
type Collected = Infer<typeof collectedValidator>;
type Hold = Doc<"holds">;
type Swept = Infer<typeof sweptValidator>;

/** Rows one scheduled collection pass deletes before it reschedules itself. */
export const COLLECT_SLICE = 256;

/**
 * The retention floor of hosted merge history. A field's current epoch and its latest checkpoint
 * are canonical and never collected; an earlier epoch, or a checkpoint a later fold superseded, is
 * collected only once no unexpired hold names it. An epoch's groups also stay while a retained
 * revision's snapshot was admitted there, since restoring it proves its bytes against them. Collection deletes at most `limit` rows a call
 * and derives its next step from what is left, so a pass that stops anywhere resumes by running
 * again.
 */
export class Retention {
  readonly #fields: Fields<MutationCtx>;
  readonly #effects: Effects<MutationCtx>;

  constructor(private readonly ctx: MutationCtx) {
    this.#fields = new Fields(ctx);
    this.#effects = new Effects(ctx);
  }

  async hold(args: {
    fieldId: Id<"fields">;
    epoch: number;
    reason: Reason;
    checkpointId?: Id<"checkpoints">;
    ttlMs: number;
  }): Promise<Id<"holds">> {
    const { ttlMs, ...held } = args;
    return await this.ctx.db.insert("holds", { ...held, expiresAt: readTime() + ttlMs });
  }

  /** Release a hold; what it kept back becomes collectable, so its field's pass is scheduled. */
  async release(holdId: Id<"holds">): Promise<void> {
    const hold = await this.ctx.db.get("holds", holdId);
    if (hold === null) return;
    await this.ctx.db.delete("holds", holdId);
    await this.schedule(hold.fieldId);
  }

  /**
   * Schedule one field's collection pass unless one is already in flight. The marker is read and
   * written in this transaction, so two schedules racing on one field serialize and one of them
   * finds the other's marker.
   */
  async schedule(fieldId: Id<"fields">, limit = COLLECT_SLICE): Promise<void> {
    const running = await this.ctx.db
      .query("passes")
      .withIndex("by_fieldid", (q) => q.eq("fieldId", fieldId))
      .first();
    if (running !== null) return;
    await this.ctx.db.insert("passes", { fieldId, limit });
    await this.ctx.scheduler.runAfter(0, COLLECT_PASS, { fieldId });
  }

  /** One bounded step of a field's scheduled pass: reschedule until nothing is left to collect. */
  async pass(fieldId: Id<"fields">): Promise<void> {
    const marker = await this.ctx.db
      .query("passes")
      .withIndex("by_fieldid", (q) => q.eq("fieldId", fieldId))
      .first();
    if (marker === null) return;
    const collected = await this.collect(fieldId, marker.limit);
    if (!collected.isDone && collected.deleted > 0) {
      await this.ctx.scheduler.runAfter(0, COLLECT_PASS, { fieldId });
      return;
    }
    await this.ctx.db.delete("passes", marker._id);
    await this.sweep();
  }

  /**
   * Schedule the orphan sweep unless one is in flight. A field's finished collection pass is what
   * can leave a blob nothing names, so it schedules one; the marker serializes racing schedules.
   */
  async sweep(): Promise<void> {
    if ((await this.#sweep()) !== null) return;
    await this.ctx.db.insert("sweeps", { name: "orphans", cursor: null });
    await this.ctx.scheduler.runAfter(0, SWEEP_PASS, {});
  }

  /** One bounded step of the orphan sweep: reschedule from its cursor until nothing is left. */
  async sweepPass(): Promise<void> {
    const marker = await this.#sweep();
    if (marker === null) return;
    const swept = await this.orphans(marker.cursor ?? null, COLLECT_SLICE);
    if (!swept.isDone) {
      await this.ctx.db.patch("sweeps", marker._id, { cursor: swept.cursor });
      await this.ctx.scheduler.runAfter(0, SWEEP_PASS, {});
      return;
    }
    await this.ctx.db.delete("sweeps", marker._id);
  }

  async #sweep(): Promise<Doc<"sweeps"> | null> {
    return await this.ctx.db
      .query("sweeps")
      .withIndex("by_name", (q) => q.eq("name", "orphans"))
      .first();
  }

  /**
   * Delete blobs no checkpoint, snapshot or other blob names, then chunks whose blob row is gone, at most
   * `limit` rows a call. A blob a hold protects is named by the checkpoint the hold names, so it is
   * never an orphan. The cursor names the phase and the creation time swept through; a blob whose
   * chunks outlast one call is revisited, since its row goes first and its chunks are then found by
   * the chunk phase.
   */
  async orphans(cursor: string | null, limit: number): Promise<Swept> {
    if (!Number.isSafeInteger(limit) || limit < 1 || limit > 4096) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "An orphan sweep limit must be an integer from 1 to 4096.",
      );
    }
    const [phase, after] = Retention.#cursor(cursor);
    let budget = limit;
    if (phase === "blobs") {
      const page = await this.ctx.db
        .query("blobs")
        .withIndex("by_creation_time", (q) => q.gt("_creationTime", after))
        .take(limit);
      let through = after;
      for (const blob of page) {
        if (budget <= 0)
          return { deleted: limit - budget, isDone: false, cursor: `blobs:${through}` };
        const [checkpoint, image, restored, snapshot] = await Promise.all([
          this.ctx.db
            .query("checkpoints")
            .withIndex("by_blobid", (q) => q.eq("blobId", blob._id))
            .first(),
          this.ctx.db
            .query("checkpoints")
            .withIndex("by_imageblobid", (q) => q.eq("imageBlobId", blob._id))
            .first(),
          this.ctx.db
            .query("checkpoints")
            .withIndex("by_restoredblobid", (q) => q.eq("restoredBlobId", blob._id))
            .first(),
          this.ctx.db
            .query("snapshots")
            .withIndex("by_blobid", (q) => q.eq("blobId", blob._id))
            .first(),
        ]);
        if (
          checkpoint === null &&
          image === null &&
          restored === null &&
          snapshot === null &&
          !(await new Blobs(this.ctx).based(blob._id))
        ) {
          await this.ctx.db.delete("blobs", blob._id);
          budget -= 1;
        }
        through = blob._creationTime;
      }
      if (page.length === limit) {
        return { deleted: limit - budget, isDone: false, cursor: `blobs:${through}` };
      }
      return { deleted: limit - budget, isDone: false, cursor: "chunks:0" };
    }
    const page = await this.ctx.db
      .query("chunks")
      .withIndex("by_creation_time", (q) => q.gt("_creationTime", after))
      .take(budget);
    let through = after;
    for (const chunk of page) {
      if ((await this.ctx.db.get("blobs", chunk.blobId)) === null) {
        await this.ctx.db.delete("chunks", chunk._id);
        budget -= 1;
      }
      through = chunk._creationTime;
    }
    return page.length < limit
      ? { deleted: limit - budget, isDone: true, cursor: null }
      : { deleted: limit - budget, isDone: false, cursor: `chunks:${through}` };
  }

  static #cursor(cursor: string | null): ["blobs" | "chunks", number] {
    if (cursor === null) return ["blobs", 0];
    const [phase, at] = cursor.split(":");
    const after = Number(at);
    if ((phase !== "blobs" && phase !== "chunks") || !Number.isFinite(after)) {
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "An orphan sweep cursor is invalid.");
    }
    return [phase, after];
  }

  /** The unexpired holds on one field epoch, whole-epoch holds and checkpoint holds alike. */
  async holds(fieldId: Id<"fields">, epoch: number): Promise<Hold[]> {
    const now = readTime();
    return await this.ctx.db
      .query("holds")
      .withIndex("by_fieldid_and_epoch_and_expiresat", (q) =>
        q.eq("fieldId", fieldId).eq("epoch", epoch).gte("expiresAt", now),
      )
      .collect();
  }

  /** Whether an unexpired hold names this checkpoint or its whole epoch. */
  async protects(checkpoint: Doc<"checkpoints">): Promise<boolean> {
    const holds = await this.holds(checkpoint.fieldId, checkpoint.epoch);
    return holds.some(
      (hold) => hold.checkpointId === undefined || hold.checkpointId === checkpoint._id,
    );
  }

  /**
   * Record that the field left `epoch`, or that what kept its history has gone: the field's
   * collection reads the epochs it holds a row for, never every epoch the field ever opened.
   */
  async retire(fieldId: Id<"fields">, epoch: number): Promise<void> {
    const field = await this.ctx.db.get("fields", fieldId);
    if (field === null || epoch >= field.epoch) return;
    const held = await this.ctx.db
      .query("retired")
      .withIndex("by_fieldid_and_epoch", (q) => q.eq("fieldId", fieldId).eq("epoch", epoch))
      .first();
    if (held === null) await this.ctx.db.insert("retired", { fieldId, epoch });
  }

  async collect(fieldId: Id<"fields">, limit: number): Promise<Collected> {
    if (!Number.isSafeInteger(limit) || limit < 1 || limit > 4096) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "A collection limit must be an integer from 1 to 4096.",
      );
    }
    const field = await this.ctx.db.get("fields", fieldId);
    if (field === null) return { deleted: 0, isDone: true, held: [], invalidated: [] };
    const spent = {
      budget: limit,
      held: [] as Collected["held"],
      invalidated: [] as Collected["invalidated"],
    };
    // An epoch stays retired while something still keeps rows of it that collection may take.
    for (let after = -1; ;) {
      const entry = await this.ctx.db
        .query("retired")
        .withIndex("by_fieldid_and_epoch", (q) =>
          q.eq("fieldId", fieldId).gt("epoch", after).lt("epoch", field.epoch),
        )
        .first();
      if (entry === null) break;
      after = entry.epoch;
      const step = await this.#epoch(field, entry.epoch, spent);
      if (step === "starved") return this.#result(limit, spent, false);
      if (step === "done") await this.ctx.db.delete("retired", entry._id);
    }
    if ((await this.#epoch(field, field.epoch, spent)) === "starved") {
      return this.#result(limit, spent, false);
    }
    if (spent.budget <= 0) return this.#result(limit, spent, false);
    const arena = await new Arena(this.ctx).collect(
      field,
      await this.#fields.checkpoint(field),
      spent.budget,
    );
    spent.budget -= arena.deleted;
    return this.#result(limit, spent, arena.isDone);
  }

  /**
   * Collect what one epoch holds that nothing keeps: every checkpoint but the current epoch's
   * latest and those a hold names, and for an earlier epoch nothing holds, its log and clock too.
   * `held` when something keeps rows collection may take later, `starved` when the budget ran out.
   */
  async #epoch(
    field: Doc<"fields">,
    epoch: number,
    spent: { budget: number; held: Collected["held"]; invalidated: Collected["invalidated"] },
  ): Promise<"done" | "held" | "starved"> {
    const holds = await this.holds(field._id, epoch);
    const pinned = new Set(holds.flatMap((hold) => hold.checkpointId ?? []));
    for (const hold of holds) {
      spent.held.push({
        epoch,
        reason: hold.reason,
        ...(hold.checkpointId === undefined ? {} : { checkpointId: hold.checkpointId }),
      });
    }
    if (holds.some((hold) => hold.checkpointId === undefined)) return "held";
    const current = epoch === field.epoch;
    const latest = current ? await this.#fields.checkpoint(field) : undefined;
    const checkpoints = await this.ctx.db
      .query("checkpoints")
      .withIndex("by_fieldid_and_epoch_and_throughcursor", (q) =>
        q.eq("fieldId", field._id).eq("epoch", epoch),
      )
      .take(pinned.size + spent.budget + 2);
    for (const checkpoint of checkpoints) {
      if (checkpoint._id === latest?._id || pinned.has(checkpoint._id)) continue;
      if (spent.budget <= 0) return "starved";
      const removed = await this.#fields.checkpointRemove(checkpoint, spent.budget);
      spent.budget -= removed.deleted;
      if (!removed.isDone) return "starved";
      spent.invalidated.push(checkpoint._id);
    }
    // The current epoch's log and clock are canonical: a pull, a replay, and admission read them.
    if (current) return "done";
    if (pinned.size > 0) return "held";
    for (const table of ["effects", "groups", "contexts", "clockNodes"] as const) {
      // A snapshot's removal retires its epoch again, so its groups and the contexts they stood on
      // are found once it goes.
      if (table !== "effects" && (await this.#snapshotted(field._id, epoch))) continue;
      if (spent.budget <= 0) return "starved";
      const removed =
        table === "effects"
          ? await this.#effects.remove(field._id, epoch, spent.budget)
          : await this.#rows(table, field._id, epoch, spent.budget);
      spent.budget -= removed.deleted;
      if (!removed.isDone) return "starved";
    }
    return "done";
  }

  #result(
    limit: number,
    spent: { budget: number; held: Collected["held"]; invalidated: Collected["invalidated"] },
    isDone: boolean,
  ): Collected {
    return {
      deleted: limit - spent.budget,
      isDone,
      held: spent.held,
      invalidated: spent.invalidated,
    };
  }

  /** Whether a retained revision's snapshot was admitted at this epoch: restoring it reads its groups. */
  async #snapshotted(fieldId: Id<"fields">, epoch: number): Promise<boolean> {
    const link = await this.ctx.db
      .query("snapshots")
      .withIndex("by_fieldid_and_epoch", (q) => q.eq("fieldId", fieldId).eq("epoch", epoch))
      .first();
    return link !== null;
  }

  /** A bounded slice of a retired epoch's rows of `table`, all keyed by field and epoch first. */
  async #rows(
    table: "groups" | "contexts" | "clockNodes",
    fieldId: Id<"fields">,
    epoch: number,
    limit: number,
  ): Promise<{ deleted: number; isDone: boolean }> {
    const rows =
      table === "groups"
        ? await this.ctx.db
            .query("groups")
            .withIndex("by_fieldid_and_epoch_and_groupid", (q) =>
              q.eq("fieldId", fieldId).eq("epoch", epoch),
            )
            .take(limit + 1)
        : table === "contexts"
          ? await this.ctx.db
              .query("contexts")
              .withIndex("by_fieldid_and_epoch_and_root", (q) =>
                q.eq("fieldId", fieldId).eq("epoch", epoch),
              )
              .take(limit + 1)
          : await this.ctx.db
              .query("clockNodes")
              .withIndex("by_fieldid_and_epoch_and_key", (q) =>
                q.eq("fieldId", fieldId).eq("epoch", epoch),
              )
              .take(limit + 1);
    const page = rows.slice(0, limit);
    for (const row of page) await this.ctx.db.delete(row._id);
    return { deleted: page.length, isDone: rows.length <= limit };
  }
}
