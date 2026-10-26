import type { FunctionHandle } from "convex/server";
import { type CommitTsPlaceholder, type Infer, v } from "convex/values";

import { EmbeddedInvariantError, hostedError } from "../../lib/error";
import { internal } from "../_generated/api";
import type { Doc, Id, MutationCtx, QueryCtx } from "../server";
import type { Head } from "./fields";

/**
 * Where a searched text's versions go (docs/laws/search.md, Hosted versions): the handles of the
 * app's generated internal mutations (`embeddedSearch:version` and `embeddedSearch:retire`,
 * `bundler/generated.ts`), and the row and field they write.
 */
export const searchValidator = v.object({
  version: v.string(),
  retire: v.string(),
  table: v.string(),
  id: v.string(),
  field: v.string(),
});
export type Searched = Infer<typeof searchValidator>;

type Mark = Doc<"searchMarks">;

/** What a settlement deletes, as a stale view of the marks found it, and that view's snapshot. */
export const settlementValidator = v.object({
  snap: v.int64(),
  drop: v.union(v.string(), v.null()),
  release: v.array(v.id("searchMarks")),
});
type Settlement = Infer<typeof settlementValidator>;

/**
 * A searched text's versions and marks (docs/laws/search.md, Hosted versions). A component writes
 * no app table, so each version is written and deleted through the app's mutations, by the
 * handles its head or its duty holds; `runMutation` runs them in the caller's transaction. Every
 * rule reads marks, never a version's text.
 */
export class Search {
  constructor(private readonly ctx: MutationCtx) {}

  /**
   * The author's version (V): the text `doc`'s placement placed, and the row's filters as this
   * transaction reads them, settling the eligible version nearest below it in the same
   * transaction (D). A placement that finds the row gone writes and settles nothing: its delete
   * owes the settlement.
   */
  async place(doc: Head, text: string): Promise<void> {
    if (doc.search === undefined) return;
    const db = this.ctx.db;
    const snap = this.ctx.meta.getSnapshotTs();
    const below = await Search.nearest(db, doc.field, snap + 1n);
    const version = await this.#version(doc.search, text, below?.version);
    if (version === null) return;
    await db.insert("searchMarks", {
      field: doc.field,
      ts: db.vars.commitTs,
      snap,
      own: true,
      hosted: false,
      version,
    });
    if (below !== null && (await this.#settled(below))) await db.delete("searchMarks", below._id);
  }

  /**
   * A filter write's version (V): the text `doc` renders and the row's filters as this
   * transaction reads them, owing its settlement to its `retire` job. It first adopts each
   * settlement of the field whose job ended without running it.
   */
  async write(doc: Head, text: string): Promise<void> {
    if (doc.search === undefined) return;
    await this.#adopt(doc.field);
    const db = this.ctx.db;
    const snap = this.ctx.meta.getSnapshotTs();
    const version = await this.#version(doc.search, text, undefined);
    if (version === null) return;
    await db.insert("searchMarks", {
      field: doc.field,
      ts: db.vars.commitTs,
      snap,
      own: true,
      hosted: true,
      version,
    });
    await this.#owe(doc.field, snap, false, doc.search);
  }

  /** A deleted row's settlement of `field`'s versions, owed to its `retire` job (D, `gone`). */
  async gone(field: string, search: Searched): Promise<void> {
    await this.#owe(field, this.ctx.meta.getSnapshotTs(), true, search);
  }

  /**
   * Every version of `doc`'s field deleted, its marks and settlements with them, and the row's
   * plain copy emptied: a reset leaves the field empty, which no version holds.
   */
  async clear(doc: Head): Promise<void> {
    if (doc.search === undefined) return;
    const db = this.ctx.db;
    const versions: string[] = [];
    for await (const mark of db
      .query("searchMarks")
      .withIndex("by_field_and_ts", (q) => q.eq("field", doc.field))) {
      versions.push(mark.version);
      await db.delete("searchMarks", mark._id);
    }
    for await (const duty of db
      .query("searchDuties")
      .withIndex("by_field_and_ts", (q) => q.eq("field", doc.field)))
      await db.delete("searchDuties", duty._id);
    await this.#retire(doc.search, versions, true);
  }

  /**
   * The settlement `id` owes, run once: by its job, or by its adopter once its job ended. A
   * settlement already run is gone, and runs nothing.
   */
  async retire(id: Id<"searchDuties">): Promise<void> {
    const duty = await this.ctx.db.get("searchDuties", id);
    if (duty === null) return;
    const settlement = await this.ctx.runQuery(
      internal.sequencer.settlement,
      { field: duty.field, ts: Search.committed(duty.ts), gone: duty.gone },
      { useStaleSnapshot: true },
    );
    if (this.#stale(settlement.snap))
      throw hostedError(
        "EMBEDDED_SNAPSHOT_STALE",
        `search: a settlement's view at ${settlement.snap} is older than its transaction's`,
      );
    if (settlement.drop !== null) await this.#retire(duty.search, [settlement.drop], false);
    for (const mark of settlement.release)
      if ((await this.ctx.db.get("searchMarks", mark)) !== null)
        await this.ctx.db.delete("searchMarks", mark);
    await this.ctx.db.delete("searchDuties", id);
  }

  /**
   * What the settlement of the version at `ts` of `field` deletes (D), read on a stale view
   * at `snap`: its own when it is ineligible, else the eligible version nearest below it, or below
   * a delete's stamp; and the marks whose settlement is then done.
   */
  static async settlement(
    this: void,
    db: QueryCtx["db"],
    snap: bigint,
    { field, ts, gone }: { field: string; ts: bigint; gone: boolean },
  ): Promise<Settlement> {
    const own = gone ? null : await Search.#mark(db, field, ts);
    if (!gone && own === null)
      throw new EmbeddedInvariantError(`search: the version of ${field} at ${ts} has no mark`);
    if (own !== null && !(await Search.eligible(db, own)))
      return { snap, drop: own.version, release: [own._id] };
    const below = await Search.nearest(db, field, ts);
    const release: Id<"searchMarks">[] = [];
    if (
      below !== null &&
      (!below.hosted || !(await Search.owes(db, field, Search.committed(below.ts))))
    )
      release.push(below._id);
    if (own !== null && (await Search.#dropped(db, own))) release.push(own._id);
    return { snap, drop: below?.version ?? null, release };
  }

  /** Whether the version at `ts` of `field` still owes its settlement. */
  static async owes(this: void, db: QueryCtx["db"], field: string, ts: bigint): Promise<boolean> {
    return (
      (await db
        .query("searchDuties")
        .withIndex("by_field_and_ts", (q) => q.eq("field", field).eq("ts", ts))
        .unique()) !== null
    );
  }

  /** The settlements of `field` whose jobs ended without running them. */
  static async ended(this: void, db: QueryCtx["db"], field: string): Promise<Id<"searchDuties">[]> {
    const ended: Id<"searchDuties">[] = [];
    for await (const duty of db
      .query("searchDuties")
      .withIndex("by_field_and_ts", (q) => q.eq("field", field))) {
      const job = duty.job === undefined ? null : await db.system.get(duty.job);
      const state = job?.state.kind;
      if (state === "failed" || state === "canceled") ended.push(duty._id);
    }
    return ended;
  }

  /**
   * Whether `mark`'s version is eligible: no mark committed inside its gap `(snap, ts)` holds
   * what it lacks, an own change or a greater snapshot. Marks below `ts` are closed once it
   * commits, so the answer never changes.
   */
  static async eligible(this: void, db: QueryCtx["db"], mark: Mark): Promise<boolean> {
    for await (const gap of db
      .query("searchMarks")
      .withIndex("by_field_and_ts", (q) =>
        q.eq("field", mark.field).gt("ts", mark.snap).lt("ts", mark.ts),
      ))
      if (gap.own || gap.snap > mark.snap) return false;
    return true;
  }

  /**
   * The eligible version of `field` nearest below `ts`. Read below a transaction's own snapshot,
   * it meets no mark a racing transaction inserts.
   */
  static async nearest(this: void, db: QueryCtx["db"], field: string, ts: bigint) {
    for await (const mark of db
      .query("searchMarks")
      .withIndex("by_field_and_ts", (q) => q.eq("field", field).lt("ts", ts))
      .order("desc"))
      if (await Search.eligible(db, mark)) return mark;
    return null;
  }

  /**
   * Whether `mark`'s version has been deleted: its successor is an author's, settled when it
   * committed, or a filter write's whose settlement has run. A successor whose own mark is gone
   * was settled too, so the next one up answers no more than it would.
   */
  static async #dropped(this: void, db: QueryCtx["db"], mark: Mark): Promise<boolean> {
    const next = await db
      .query("searchMarks")
      .withIndex("by_field_and_ts", (q) => q.eq("field", mark.field).gt("ts", mark.ts))
      .first();
    return (
      next !== null &&
      (!next.hosted || !(await Search.owes(db, mark.field, Search.committed(next.ts))))
    );
  }

  static async #mark(this: void, db: QueryCtx["db"], field: string, ts: bigint) {
    return await db
      .query("searchMarks")
      .withIndex("by_field_and_ts", (q) => q.eq("field", field).eq("ts", ts))
      .unique();
  }

  /**
   * Whether the version `below` names, which this transaction deleted, is settled: an author's
   * is, and a filter write's once its `retire` ran, read on a stale view, as that job deletes the
   * duty. A view older than this transaction's answers no, and the mark stays.
   */
  async #settled(below: Mark): Promise<boolean> {
    if (!below.hosted) return true;
    const view = await this.ctx.runQuery(
      internal.sequencer.owing,
      { field: below.field, ts: Search.committed(below.ts) },
      { useStaleSnapshot: true },
    );
    return !this.#stale(view.snap) && !view.owes;
  }

  /**
   * Each settlement of `field` whose job ended, run in this transaction: an ended job never runs
   * again, and its adopters serialize on the field's head, so each is adopted once. A stale view
   * adopts none, leaving them to the next.
   */
  async #adopt(field: string): Promise<void> {
    const view = await this.ctx.runQuery(
      internal.sequencer.ended,
      { field },
      { useStaleSnapshot: true },
    );
    if (this.#stale(view.snap)) return;
    for (const duty of view.duties) await this.retire(duty);
  }

  async #owe(field: string, snap: bigint, gone: boolean, search: Searched): Promise<void> {
    const db = this.ctx.db;
    const duty = await db.insert("searchDuties", {
      field,
      ts: db.vars.commitTs,
      snap,
      gone,
      search,
    });
    const job = await this.ctx.scheduler.runAfter(0, internal.sequencer.retire, { duty });
    await db.patch("searchDuties", duty, { job });
  }

  /** A stored commit timestamp, which Convex resolves at commit, so a read never holds the placeholder. */
  static committed(this: void, ts: bigint | CommitTsPlaceholder): bigint {
    if (typeof ts !== "bigint") throw new EmbeddedInvariantError("search: a mark read uncommitted");
    return ts;
  }

  /** Convex documents that a stale view may answer an older snapshot than its transaction's. */
  #stale(snap: bigint): boolean {
    return snap < this.ctx.meta.getSnapshotTs();
  }

  async #version(search: Searched, text: string, drop: string | undefined) {
    const { version, table, id, field } = search;
    const written: unknown = await this.ctx.runMutation(Search.#handle(version), {
      table,
      id,
      field,
      text,
      ...(drop === undefined ? {} : { drop }),
    });
    return typeof written === "string" ? written : null;
  }

  async #retire(search: Searched, versions: string[], empty: boolean): Promise<void> {
    const { retire, table, id, field } = search;
    await this.ctx.runMutation(Search.#handle(retire), {
      table,
      versions,
      ...(empty ? { id, field } : {}),
    });
  }

  static #handle(this: void, handle: string): FunctionHandle<"mutation"> {
    if (!Search.#mutation(handle))
      throw new EmbeddedInvariantError(`sequencer: ${handle} names no function`);
    return handle;
  }

  static #mutation(this: void, handle: string): handle is FunctionHandle<"mutation"> {
    return handle.startsWith("function://");
  }
}
