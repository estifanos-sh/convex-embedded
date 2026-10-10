import type { Infer } from "convex/values";

import { hostedError } from "../lib/error";
import type { internal } from "./_generated/api";
import { Reference } from "../lib/reference";
import { Allowance } from "./allowance";
import { CHUNK_SLICE } from "./blob";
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
 * The retention floor of hosted merge history. A field's log and its latest checkpoint are
 * canonical and never collected; a checkpoint a later push superseded is collected only once no
 * unexpired hold names it or the whole field. Collection deletes at most `limit` rows a call and
 * derives its next step from what is left, so a pass that stops anywhere resumes by running again.
 */
export class Retention {
  readonly #fields: Fields<MutationCtx>;

  constructor(private readonly ctx: MutationCtx) {
    this.#fields = new Fields(ctx);
  }

  async hold(args: {
    fieldId: Id<"fields">;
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
   * Delete blobs no checkpoint names and no image is being written to, then chunks whose blob row
   * is gone, at most `limit` rows a call and {@link CHUNK_SLICE} chunks. A blob a hold protects is named by the checkpoint the hold names, so it is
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
        const image = await this.ctx.db
          .query("checkpoints")
          .withIndex("by_imageblobid", (q) => q.eq("imageBlobId", blob._id))
          .first();
        const building = await this.ctx.db
          .query("images")
          .withIndex("by_blobid", (q) => q.eq("blobId", blob._id))
          .first();
        if (image === null && building === null) {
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
    const take = Math.min(budget, CHUNK_SLICE);
    const page = await this.ctx.db
      .query("chunks")
      .withIndex("by_creation_time", (q) => q.gt("_creationTime", after))
      .take(take);
    let through = after;
    for (const chunk of page) {
      if ((await this.ctx.db.get("blobs", chunk.blobId)) === null) {
        await this.ctx.db.delete("chunks", chunk._id);
        budget -= 1;
      }
      through = chunk._creationTime;
    }
    return page.length < take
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

  /**
   * An unexpired hold naming `checkpointId`, or the whole field when it is `undefined`: one index
   * range, however many holds the field has.
   */
  async #hold(
    fieldId: Id<"fields">,
    checkpointId: Id<"checkpoints"> | undefined,
  ): Promise<Hold | null> {
    const now = readTime();
    return await this.ctx.db
      .query("holds")
      .withIndex("by_fieldid_and_checkpointid_and_expiresat", (q) =>
        q.eq("fieldId", fieldId).eq("checkpointId", checkpointId).gte("expiresAt", now),
      )
      .first();
  }

  /** Whether an unexpired hold names this checkpoint or its whole field. */
  async protects(checkpoint: Doc<"checkpoints">): Promise<boolean> {
    return (
      (await this.#hold(checkpoint.fieldId, undefined)) !== null ||
      (await this.#hold(checkpoint.fieldId, checkpoint._id)) !== null
    );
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
    const checkpoints = await this.#checkpoints(field, spent);
    if (checkpoints === "starved") return this.#result(limit, spent, false);
    if (checkpoints === "held") return this.#result(limit, spent, spent.budget > 0);
    const floor = await this.#log(field, spent);
    if (floor === "starved") return this.#result(limit, spent, false);
    if (floor !== undefined && (await this.#arena(field, floor, spent)) === "starved")
      return this.#result(limit, spent, false);
    return this.#result(limit, spent, spent.budget > 0);
  }

  /**
   * Collect the arena roots below the newest one at or below the image floor, and the page versions
   * no root still kept reads: a version superseded at or before the oldest kept root was live only
   * at roots older than it. What it reads is what it deletes, plus the one root it keeps.
   */
  async #arena(
    field: Doc<"fields">,
    floor: bigint,
    spent: { budget: number },
  ): Promise<"done" | "starved"> {
    const kept = await this.ctx.db
      .query("roots")
      .withIndex("by_fieldid_and_through", (q) => q.eq("fieldId", field._id).lte("through", floor))
      .order("desc")
      .first();
    if (kept === null) return "done";
    const through = Retention.#committed(kept.through);
    const doomed = await this.ctx.db
      .query("roots")
      .withIndex("by_fieldid_and_through", (q) => q.eq("fieldId", field._id).lt("through", through))
      .take(spent.budget + 1);
    for (const root of doomed.slice(0, spent.budget)) await this.ctx.db.delete("roots", root._id);
    spent.budget -= Math.min(doomed.length, spent.budget);
    if (doomed.length > 0 && spent.budget <= 0) return "starved";
    const oldest = Retention.#committed(kept.cursor);
    for (const tree of ["values", "order", "root"] as const) {
      const versions = await this.ctx.db
        .query("arenaPages")
        .withIndex("by_fieldid_and_tree_and_until_and_position", (q) =>
          q.eq("fieldId", field._id).eq("tree", tree).gte("until", 0n).lte("until", oldest),
        )
        .take(spent.budget + 1);
      for (const page of versions.slice(0, spent.budget)) {
        await this.ctx.db.delete("arenaPages", page._id);
      }
      spent.budget -= Math.min(versions.length, spent.budget);
      if (versions.length > 0 && spent.budget <= 0) return "starved";
    }
    return "done";
  }

  /** A committed cursor; collection runs in its own transaction, after every write it reads. */
  static #committed(this: void, cursor: bigint | Doc<"roots">["cursor"]): bigint {
    if (typeof cursor === "bigint") return cursor;
    throw hostedError("EMBEDDED_INVARIANT", "Collection read a cursor its own transaction wrote.");
  }

  /**
   * Collect every checkpoint but the field's latest and those a hold names; a hold on the whole
   * field keeps them all. `starved` when the budget ran out.
   */
  async #checkpoints(
    field: Doc<"fields">,
    spent: { budget: number; held: Collected["held"]; invalidated: Collected["invalidated"] },
  ): Promise<"done" | "held" | "starved"> {
    // Every unexpired hold is reported, read as the allowance admits.
    const allowance = new Allowance(this.ctx);
    const now = readTime();
    const pinned = new Set<Id<"checkpoints">>();
    let whole = false;
    for await (const hold of this.ctx.db
      .query("holds")
      .withIndex("by_fieldid_and_expiresat", (q) =>
        q.eq("fieldId", field._id).gte("expiresAt", now),
      )) {
      if (await allowance.spent()) return "starved";
      spent.held.push({
        reason: hold.reason,
        ...(hold.checkpointId === undefined ? {} : { checkpointId: hold.checkpointId }),
      });
      if (hold.checkpointId === undefined) whole = true;
      else pinned.add(hold.checkpointId);
    }
    if (whole) return "held";
    const latest = await this.#fields.checkpoint(field);
    for await (const checkpoint of this.ctx.db
      .query("checkpoints")
      .withIndex("by_fieldid_and_throughcursor", (q) => q.eq("fieldId", field._id))) {
      if (await allowance.spent()) return "starved";
      if (checkpoint._id === latest?._id || pinned.has(checkpoint._id)) continue;
      if (spent.budget <= 0) return "starved";
      const removed = await this.#fields.checkpointRemove(checkpoint, spent.budget);
      spent.budget -= removed.deleted;
      if (!removed.isDone) return "starved";
      spent.invalidated.push(checkpoint._id);
    }
    return "done";
  }

  /**
   * Collect the field's log below every state image a remaining checkpoint names: a replica behind
   * that cut installs the image, and a stale author's witness facts ship as `learned` from the
   * per-group rows, which stay, since admitting a stale author reads them. The floor is raised
   * before any effect goes, so a causal read never meets a gap it is not told is `stale`.
   * `starved` when the budget ran out.
   */
  async #log(
    field: Doc<"fields">,
    spent: { budget: number; held: Collected["held"]; invalidated: Collected["invalidated"] },
  ): Promise<bigint | undefined | "starved"> {
    // What remains is the latest checkpoint and those a hold names, read as the allowance admits.
    const allowance = new Allowance(this.ctx);
    const cuts: (bigint | undefined)[] = [];
    for await (const checkpoint of this.ctx.db
      .query("checkpoints")
      .withIndex("by_fieldid_and_throughcursor", (q) => q.eq("fieldId", field._id))) {
      if (await allowance.spent()) return "starved";
      cuts.push(checkpoint.image === undefined ? undefined : Fields.cut(checkpoint.image));
    }
    if (cuts.length === 0 || cuts.some((cut) => cut === undefined)) return undefined;
    const floor = cuts.reduce<bigint>(
      (low, cut) => (cut !== undefined && cut < low ? cut : low),
      cuts[0] ?? 0n,
    );
    const held = await this.ctx.db
      .query("floors")
      .withIndex("by_fieldid", (q) => q.eq("fieldId", field._id))
      .unique();
    if (held === null) await this.ctx.db.insert("floors", { fieldId: field._id, through: floor });
    else if (held.through < floor) await this.ctx.db.patch("floors", held._id, { through: floor });
    const doomed = await this.ctx.db
      .query("effects")
      .withIndex("by_fieldid_and_appendcursor", (q) =>
        q.eq("fieldId", field._id).lte("appendCursor", floor),
      )
      .take(spent.budget + 1);
    for (const effect of doomed.slice(0, spent.budget)) {
      await this.ctx.db.delete("effects", effect._id);
    }
    const taken = Math.min(doomed.length, spent.budget);
    spent.budget -= taken;
    return doomed.length > taken ? "starved" : floor;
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
}
