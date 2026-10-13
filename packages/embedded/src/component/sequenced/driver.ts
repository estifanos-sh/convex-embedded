import type { GenericActionCtx } from "convex/server";

import { LIMITS } from "../../lib/limits";
import { internal } from "../_generated/api";
import type { DataModel, Id } from "../server";

export type Listing = { field: string; ids: Id<"queue">[] }[];

/**
 * The sequencer driver: one action for every field's chain, so its cost follows how long anything
 * is being typed, not how many fields are (finding 37). Each field's chain is one batch after
 * another, each its own transaction; different fields' batches touch disjoint rows and run at once.
 * A list of every queue, read in a query (a snapshot, conflicting with nothing), names each batch's
 * records, which the batch reads by id: a record a push commits after the list joins a later batch,
 * so no wait decides which. Whenever a batch ends the queues are listed again, past the records
 * still being placed, and every field with records and no batch running starts one; that list is
 * also the next one for the fields still running, which take it as it is when it is full (a
 * backlog) and read again otherwise, so records pushed during a batch join the next one. Once no
 * batch runs and the list is empty, the driver stops and lists once more: a record a push queued
 * before the stop is in that list, and the driver resumes unless a wake already started another;
 * one queued after it wakes a fresh driver. No chain mutation reads a queue's range, so none meets
 * a push. An action drives it rather than mutations rescheduling themselves: a scheduled mutation
 * due a few milliseconds ahead can leave the scheduler idle for five seconds (finding 30), and a
 * batch's optimistic concurrency retries run in the action's own call.
 */
export class Driver {
  /** Each field's batch limit: halved by a failed batch, doubled back by one that succeeds. */
  readonly #limits = new Map<string, number>();
  readonly #running = new Map<string, Promise<void>>();
  readonly #placing = new Map<string, Id<"queue">[]>();
  /** Fields whose batch failed: the list read while it ran lacks its records, so it lists again. */
  readonly #failed = new Set<string>();
  #started = 0;
  #known: Listing = [];

  constructor(
    private readonly ctx: GenericActionCtx<DataModel>,
    private readonly term: number,
  ) {}

  #limit(field: string): number {
    return this.#limits.get(field) ?? LIMITS.sequencerBatch;
  }

  #start(field: string, ids: Id<"queue">[]): void {
    const limit = this.#limit(field);
    const batch = ids.slice(0, limit);
    this.#started++;
    this.#failed.delete(field);
    this.#placing.set(field, batch);
    this.#running.set(
      field,
      this.ctx.runMutation(internal.sequencer.sequence, { field, ids: batch }).then(
        () => {
          this.#limits.set(field, Math.min(LIMITS.sequencerBatch, limit * 2));
          this.#running.delete(field);
          this.#placing.delete(field);
        },
        (error: unknown) => {
          // A batch that failed placed nothing: it lost its optimistic concurrency retries, or
          // ran past Convex's time limit. Its field runs again half as large, so a batch that
          // cannot fit shrinks to one record, and no other field waits on it. Dying here would
          // leave the driver marked running with nothing driving it.
          console.error(`sequencer: a batch of ${field} failed; running a smaller one`, error);
          this.#limits.set(field, Math.max(1, Math.floor(limit / 2)));
          this.#failed.add(field);
          this.#running.delete(field);
          this.#placing.delete(field);
        },
      ),
    );
  }

  async #list(): Promise<Listing> {
    try {
      return await this.ctx.runQuery(internal.sequencer.queued, {
        limit: LIMITS.sequencerBatch,
        after: [...this.#placing.values()].flat(),
      });
    } catch (error) {
      console.error("sequencer: listing the queues failed", error);
      return [];
    }
  }

  /** Drive until no record is queued, or hand over to a fresh action after its relay bound. */
  async run(): Promise<void> {
    const { ctx, term } = this;
    while (this.#started < LIMITS.sequencerRelay) {
      if (this.#running.size > 0) {
        await Promise.race(this.#running.values());
        // A field whose list was full when its batch began takes it as it is.
        for (const { field, ids } of this.#known)
          if (
            !this.#running.has(field) &&
            !this.#failed.has(field) &&
            ids.length >= this.#limit(field)
          )
            this.#start(field, ids);
      }
      this.#known = await this.#list();
      for (const { field, ids } of this.#known)
        if (!this.#running.has(field) && ids.length > 0) this.#start(field, ids);
      if (this.#running.size > 0) continue;
      try {
        await ctx.runMutation(internal.sequencer.stop, { term });
        // A record queued before the stop is in this list; one queued after it wakes a driver. A
        // list that failed may have missed one, so the driver resumes.
        const left = await ctx
          .runQuery(internal.sequencer.queued, { limit: 1, after: [] })
          .catch(() => undefined);
        if (left?.length === 0) return;
        if (!(await ctx.runMutation(internal.sequencer.resume, { term }))) return;
        this.#known = [];
      } catch (error) {
        console.error("sequencer: stopping the driver failed", error);
      }
    }
    await Promise.all(this.#running.values());
    await ctx.runMutation(internal.sequencer.relay, { term });
  }
}
