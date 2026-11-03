import type { GenericActionCtx } from "convex/server";
import { ConvexError, v } from "convex/values";

import { LIMITS } from "../../lib/limits";
import { DocumentSize } from "../../lib/size";
import { internal } from "../_generated/api";
import { Meter } from "../meter";
import type { DataModel, Id, MutationCtx, QueryCtx } from "../server";
import { Detached } from "./detached";
import type { Handles } from "./handles";
import { Search } from "./search";
import type { Failure } from "../../../../../docs/spec/fields/merge.yaml";
import type {
  Halve,
  Lead,
  Overload,
  Reject,
  Row,
  Seeded,
  Wake,
  Window,
} from "../../../../../docs/spec/fields/sequencer.yaml";

export type Listing = { field: string; ids: Id<"queue">[] }[];

export const listingValidator = v.array(
  v.object({ field: v.string(), ids: v.array(v.id("queue")) }),
);

/** Every queue's next batch, and the term the driver row names as it was read. */
export interface Listed {
  readonly term: number;
  readonly listing: Listing;
}

/**
 * The sequencer driver: one action for every field's chain, so its cost follows how long anything
 * is being typed, not how many fields are. Each field's chain is one batch after
 * another, each its own transaction; different fields' batches touch disjoint rows and run at once,
 * at most `sequencerRunning` of them ({@link Window}). A list of the queues, read in a query (a
 * snapshot, conflicting with nothing), names each batch's records, which the batch reads by id: a
 * record a push commits after the list joins a later batch, so no wait decides which. Once no
 * batch runs and the list is empty, the driver stops and lists once more: a record a push queued
 * before the stop is in that list, and the driver resumes unless a wake already started another;
 * one queued after it wakes a fresh driver. Each list carries the driver's current term, and a
 * term a wake has superseded starts nothing more: it ends once its running batches do, so at most
 * one term starts batches. Its
 * batches call the search handles the wake that started it was handed; a batch refused
 * `EMBEDDED_DEFINITION` met one the app no longer has (a deploy moved it), so the driver stops at
 * once rather than run it again, and the next push's wake, or the next device call that hands the
 * component handles (`Owed`), starts a term with its own. Any other failure of a batch is its
 * field's alone: the field runs again half as large, and a batch of one record that fails is that
 * record's own failure, which refuses it (`sequencer.reject`, {@link Reject}) and
 * moves the field past it, unless it lost to contention (Convex's optimistic concurrency failure),
 * which is no failure of the record's. A contended record, and one whose refusal itself fails,
 * rests: it stays queued and holds its field, which this term lists no further, for the next term
 * a wake starts. An action drives it rather than mutations
 * rescheduling themselves: a scheduled mutation due a few milliseconds ahead can leave the
 * scheduler idle for five seconds (measured), and a batch's optimistic concurrency retries run in
 * the action's own call.
 */
export class Driver {
  /** Each field's batch limit: halved by a failed batch, doubled back by one that succeeds. */
  readonly #limits = new Map<string, number>();
  readonly #running = new Map<string, Promise<void>>();
  /**
   * Records left queued for the next term, each holding its field (`queued`): one whose batch of
   * one lost to contention, or whose refusal failed.
   */
  readonly #resting = new Set<Id<"queue">>();
  #started = 0;
  #from: string | undefined;
  #next: Listing = [];
  #refused = false;
  #seeded: Listing | undefined;

  constructor(
    private readonly ctx: GenericActionCtx<DataModel>,
    private readonly term: number,
    private readonly handles: Handles | undefined,
    seeded?: Listing,
    from?: string,
  ) {
    this.#seeded = seeded;
    this.#from = from;
  }

  /**
   * Whether a call with `handles` has a term to start: no driver runs with them, or its job ended,
   * and a record is queued. Read on a stale view (`Owed.check`), so the queue read meets no push.
   */
  static async due(this: void, db: QueryCtx["db"], handles: Handles | undefined): Promise<boolean> {
    if ((await Driver.#starting(db, handles)) === null) return false;
    return (await db.query("queue").withIndex("by_field").first()) !== null;
  }

  /**
   * The term a wake with `handles` starts after, and the driver's row it replaces, absent before
   * the first wake ({@link Row}): no driver runs with them, or its job ended. `null` when one runs
   * with them, and the wake writes nothing.
   */
  static async #starting(
    this: void,
    db: QueryCtx["db"],
    handles: Handles | undefined,
  ): Promise<{ readonly term: number; readonly row: Id<"sequencers"> | undefined } | null> {
    const driver = await db.query("sequencers").first();
    if (driver === null) return { term: 0, row: undefined };
    const same =
      driver.handles?.version === handles?.version && driver.handles?.retire === handles?.retire;
    const starting = { term: driver.term, row: driver._id };
    if (!driver.running || !same) return starting;
    // A driver whose job is gone (it failed, or was canceled) runs nothing: start another.
    const job = driver.job === undefined ? null : await db.system.get(driver.job);
    return job === null || job.state.kind === "pending" || job.state.kind === "inProgress"
      ? null
      : starting;
  }

  /** Whether a driver runs with `handles` and its job lives, as `db` holds them. */
  static async live(
    this: void,
    db: QueryCtx["db"],
    handles: Handles | undefined,
  ): Promise<boolean> {
    return (await Driver.#starting(db, handles)) === null;
  }

  /**
   * Starts the next term with `handles` unless one runs with them. It reads only the driver's
   * row and job, never a queue, in its own transaction, so no push's enqueue meets it: a push's
   * wake follows the record it queued, and a revive follows a stale view that found one (`due`); a
   * term that finds every queue empty lists, stops and ends ({@link Wake}). The queues as the
   * stale view lists them ({@link Seeded}) go first to the wake's own batch, the rest to the term
   * ({@link Lead}).
   */
  static async wake(this: void, ctx: MutationCtx, handles: Handles | undefined): Promise<void> {
    const carried = handles === undefined ? {} : { handles };
    const seen = await ctx.runQuery(internal.jobs.driving, carried, { useStaleSnapshot: true });
    const current = seen.snap >= ctx.meta.getSnapshotTs();
    if (seen.live && current) return;
    const starting = await Driver.#starting(ctx.db, handles);
    if (starting === null) return;
    const listing = current ? await Driver.#lead(ctx, seen.listing, handles) : undefined;
    if (listing?.length === 0) return;
    const term = starting.term + 1;
    const seeded = listing === undefined ? {} : { listing };
    const fits = await new Meter(ctx).reserve(
      Meter.plus(Meter.STEP, {
        functionsScheduled: 1,
        scheduledFunctionArgsBytes: DocumentSize.value({ term, ...carried, ...seeded }),
      }),
    );
    const job = await ctx.scheduler.runAfter(0, internal.jobs.drive, {
      term,
      ...carried,
      ...(fits ? seeded : {}),
    });
    const driver = { running: true, job, term, ...(handles === undefined ? {} : { handles }) };
    if (starting.row === undefined) await ctx.db.insert("sequencers", driver);
    else await ctx.db.replace(starting.row, driver);
  }

  /**
   * The wake's own batch ({@link Lead}, {@link Halve}): what a term still owes of `listing`, or
   * `undefined` for a term that lists for itself.
   */
  static async #lead(
    this: void,
    ctx: MutationCtx,
    listing: Listing | undefined,
    handles: Handles | undefined,
  ): Promise<Listing | undefined> {
    const [first, ...rest] = listing ?? [];
    if (first === undefined) return listing;
    const { field, ids } = first;
    try {
      await ctx.runMutation(internal.sequencer.sequence, {
        field,
        ids,
        ...(handles === undefined ? {} : { handles }),
      });
    } catch {
      return [{ field, ids: ids.slice(0, Math.max(1, Math.floor(ids.length / 2))) }, ...rest];
    }
    const left = await Promise.all(ids.map((id) => ctx.db.get(id)));
    if (left.some((entry) => entry !== null)) return [first, ...rest];
    if (rest.length > 0 || ids.length < LIMITS.sequencerBatch) return rest;
    return undefined;
  }

  /**
   * The oldest `limit` queued records of each of the next `fields` fields after `from`, wrapping
   * ({@link Window}): none of a field `running`, nor at or after a `resting` record of its field.
   */
  static async list(
    this: void,
    db: QueryCtx["db"],
    limit: number,
    fields: number,
    running: readonly string[],
    resting: readonly Id<"queue">[],
    from: string | undefined,
  ): Promise<Listing> {
    const busy = new Set(running);
    const held = new Set<string>(resting);
    const listing: Listing = [];
    const past = async (field: string | undefined) =>
      await db
        .query("queue")
        .withIndex("by_field", (q) => (field === undefined ? q : q.gt("field", field)))
        .first();
    let wrapped = from === undefined;
    let head = await past(from);
    while (listing.length < fields) {
      if (head === null) {
        if (wrapped) break;
        wrapped = true;
        head = await past(undefined);
        continue;
      }
      const { field, _id: first, _creationTime: since } = head;
      if (wrapped && from !== undefined && field > from) break;
      if (!busy.has(field) && !held.has(first)) {
        const ids = [first];
        const rest = db
          .query("queue")
          .withIndex("by_field", (q) => q.eq("field", field).gt("_creationTime", since));
        for await (const entry of rest) {
          if (ids.length >= limit || held.has(entry._id)) break;
          ids.push(entry._id);
        }
        listing.push({ field, ids });
      }
      head = await past(field);
    }
    return listing;
  }

  /**
   * The sequencer woken when `wake`, and each owed job run again, as the meter allows, the
   * scheduler's budget among it: each step schedules one job and holds back the revive that
   * carries the rest, so the transaction never crosses Convex's limit on scheduled functions.
   */
  static async revive(
    this: void,
    ctx: MutationCtx,
    handles: Handles | undefined,
    wake: boolean,
  ): Promise<void> {
    if (wake) await Driver.wake(ctx, handles);
    const meter = new Meter(ctx);
    const search = new Search(ctx, handles);
    const detached = new Detached(ctx, handles);
    const carried = handles === undefined ? {} : { handles };
    for await (const owed of ctx.db.query("owed")) {
      const args = DocumentSize.value({ ...carried, ...owed, wake });
      const step = Meter.plus(Meter.STEP, {
        functionsScheduled: 2,
        scheduledFunctionArgsBytes: 2 * args,
      });
      if (!(await meter.reserve(step))) {
        await ctx.scheduler.runAfter(0, internal.jobs.revive, { ...carried, wake: false });
        return;
      }
      if ("duty" in owed) {
        if ((await ctx.db.get("searchDuties", owed.duty)) !== null) await search.revive(owed.duty);
      } else await detached.wake(owed.field);
      await ctx.db.delete("owed", owed._id);
    }
  }

  #limit(field: string): number {
    return this.#limits.get(field) ?? LIMITS.sequencerBatch;
  }

  #start(field: string, ids: Id<"queue">[]): void {
    this.#from = field;
    this.#running.set(field, this.#place(field, ids.slice(0, this.#limit(field))));
  }

  /** Place `batch`, again while Convex refuses it for its concurrency ({@link Overload}). */
  async #place(field: string, batch: Id<"queue">[]): Promise<void> {
    const limit = this.#limit(field);
    for (;;) {
      this.#started++;
      try {
        await this.ctx.runMutation(internal.sequencer.sequence, {
          field,
          ids: batch,
          ...(this.handles === undefined ? {} : { handles: this.handles }),
        });
        this.#limits.set(field, Math.min(LIMITS.sequencerBatch, limit * 2));
        break;
      } catch (error) {
        if (!Driver.#overloaded(error)) await this.#fail(field, batch, error);
        else if (this.#started < LIMITS.sequencerRelay && !this.#refused) continue;
        break;
      }
    }
    this.#running.delete(field);
  }

  /**
   * A batch that failed placed nothing: it lost its optimistic concurrency retries, ran past
   * Convex's time limit, or a version of its text was refused (a document past Convex's size, or
   * the app's own versions function throwing). Its field runs again half as large, so a batch that
   * cannot be placed shrinks to one record, whose failure is its own and refuses it, or, lost to
   * contention, rests it; no other field waits on it. Dying here would leave the driver marked
   * running with nothing driving it.
   */
  async #fail(field: string, batch: Id<"queue">[], error: unknown): Promise<void> {
    console.error(`sequencer: a batch of ${batch.length} of ${field} failed`, error);
    const [only] = batch;
    if (Search.moved(error)) this.#refused = true;
    else if (batch.length === 1 && only !== undefined && Driver.#contended(error))
      this.#resting.add(only);
    else if (batch.length === 1 && only !== undefined) await this.#refuse(field, only, error);
    else this.#limits.set(field, Math.max(1, Math.floor(batch.length / 2)));
  }

  /** convex-backend `application_function_runner/mod.rs` `TooManyConcurrentRequests`'s wording. */
  static #overloaded(this: void, error: unknown): boolean {
    return error instanceof Error && error.message.includes("Too many concurrent requests");
  }

  /**
   * Whether `error` is Convex's optimistic concurrency failure, its retries spent: contention, not
   * the record's own failure, so the record rests for the next term rather than being refused.
   * Matched on Convex's own wording as a part of the message (convex-backend
   * `crates/errors/src/lib.rs` at a3099d84, `user_occ` and `OCC_ERROR_MSG`), as `Search` matches
   * a moved handle; a release that rewords it refuses a contended record as its own failure.
   */
  static #contended(this: void, error: unknown): boolean {
    if (!(error instanceof Error)) return false;
    const message = error.message;
    return (
      message.includes("changed while this mutation was being run") ||
      message.includes("this mutation changed while it was being run")
    );
  }

  /**
   * Refuse `id` with its batch's `error` as a push refuses a record whose handler threw
   * (`EMBEDDED_REJECTED`, with the `ConvexError` data it threw, {@link Failure}).
   */
  async #refuse(field: string, id: Id<"queue">, failed: unknown): Promise<void> {
    try {
      await this.ctx.runMutation(internal.sequencer.reject, {
        field,
        id,
        ...(failed instanceof ConvexError ? { data: failed.data } : {}),
        ...(this.handles === undefined ? {} : { handles: this.handles }),
      });
    } catch (error) {
      console.error(
        `sequencer: refusing a record of ${field} failed; it waits for a new term`,
        error,
      );
      if (Search.moved(error)) this.#refused = true;
      else this.#resting.add(id);
    }
  }

  async #list(): Promise<Listed> {
    try {
      return await this.ctx.runQuery(internal.jobs.queued, {
        limit: LIMITS.sequencerBatch,
        fields: LIMITS.sequencerRunning,
        running: [...this.#running.keys()],
        resting: [...this.#resting],
        ...(this.#from === undefined ? {} : { from: this.#from }),
      });
    } catch (error) {
      console.error("sequencer: listing the queues failed", error);
      return { term: this.term, listing: [] };
    }
  }

  /** Drive until no record is queued, or hand over to a fresh action after its relay bound. */
  async run(): Promise<void> {
    const { ctx, term } = this;
    while (this.#started < LIMITS.sequencerRelay) {
      if (this.#running.size > 0) {
        await Promise.race(this.#running.values());
        if (this.#refused) {
          await Promise.all(this.#running.values());
          await ctx.runMutation(internal.jobs.stop, { term });
          return;
        }
      }
      if (this.#next.length === 0) {
        const seeded = this.#seeded;
        this.#seeded = undefined;
        const listed = seeded === undefined ? await this.#list() : { term, listing: seeded };
        if (listed.term !== term) {
          await Promise.all(this.#running.values());
          return;
        }
        this.#next = listed.listing;
      }
      for (let next = this.#next.shift(); next !== undefined; next = this.#next.shift()) {
        this.#start(next.field, next.ids);
        if (this.#running.size >= LIMITS.sequencerRunning) break;
      }
      if (this.#running.size > 0) continue;
      try {
        await ctx.runMutation(internal.jobs.stop, { term });
        // A record queued before the stop is in this list; one queued after it wakes a driver. A
        // list that failed may have missed one, so the driver resumes.
        const left = await ctx
          .runQuery(internal.jobs.queued, {
            limit: 1,
            fields: 1,
            running: [],
            resting: [...this.#resting],
          })
          .catch(() => undefined);
        if (left?.listing.length === 0 || (left !== undefined && left.term !== term)) return;
        if (!(await ctx.runMutation(internal.jobs.resume, { term }))) return;
      } catch (error) {
        console.error("sequencer: stopping the driver failed", error);
      }
    }
    await Promise.all(this.#running.values());
    if (this.#refused) {
      await ctx.runMutation(internal.jobs.stop, { term });
      return;
    }
    await ctx.runMutation(internal.jobs.relay, {
      term,
      ...(this.handles === undefined ? {} : { handles: this.handles }),
      ...(this.#from === undefined ? {} : { from: this.#from }),
    });
  }
}
