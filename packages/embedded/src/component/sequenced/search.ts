import type { FunctionReturnType, OptionalRestArgs } from "convex/server";
import { type CommitTsPlaceholder, ConvexError, type Infer, v } from "convex/values";

import { EmbeddedInvariantError } from "../../lib/error";
import type { Usage } from "../../lib/limit";
import { LIMITS } from "../../lib/limits";
import { record } from "../../lib/record";
import { internal } from "../_generated/api";
import { Meter } from "../meter";
import type { Doc, Id, MutationCtx, QueryCtx } from "../server";
import type { Fresh, Head } from "./fields";
import type { Handles, Searched } from "./handles";
import type { Collect, Versions } from "../../../../../docs/spec/search/versions.yaml";
import type { Written } from "../../../../../docs/spec/mutations/commit/timestamps.yaml";
import type { Searched as SearchedLaw } from "../../../../../docs/spec/sync/reset.md";

type Mark = Doc<"searchMarks">;

/**
 * What a settlement deletes, as a stale view of the marks found it, and that view's snapshot: a
 * version and the marks that go with it.
 */
export const settlementValidator = v.object({
  snap: v.int64(),
  drop: v.union(v.string(), v.null()),
  release: v.array(v.id("searchMarks")),
});
type Settlement = Infer<typeof settlementValidator>;

/**
 * A searched text's versions and marks ({@link Versions}). A component writes
 * no app table, so each version is written and deleted through the app's mutations, by the
 * `handles` its caller was handed; `runMutation` runs them in the caller's transaction. Without
 * them no version is written, and a deleted one stays in the app's table, its mark gone. Every
 * rule reads marks, never a version's text.
 */
export class Search {
  constructor(
    private readonly ctx: MutationCtx,
    private readonly handles: Handles | undefined,
  ) {}

  /**
   * The author's version (V): the text `doc`'s placement placed, and the row's filters as this
   * transaction reads them, settling the version nearest below it in the same
   * transaction (D). A placement that finds the row gone writes and settles nothing: its delete
   * owes the settlement. One whose transaction already wrote the field's version rewrites that
   * version (`#rewrite`). A field's `first` version, which a restore's write starting it places,
   * has none to rewrite or settle.
   */
  async place(doc: Head | Fresh, text: string, first = false): Promise<void> {
    if (doc.search === undefined) return;
    if (!first && (await this.#rewrite(doc.field, doc.search, text))) return;
    const db = this.ctx.db;
    const snap = this.ctx.meta.getSnapshotTs();
    const below = first ? null : await Search.nearest(db, doc.field, snap + 1n);
    const version = await this.#version(doc.search, text, { drop: below?.version });
    if (version === null) return;
    await db.insert("searchMarks", {
      field: doc.field,
      ts: db.vars.commitTs,
      snap,
      version,
    });
    if (below !== null) await db.delete("searchMarks", below._id);
  }

  /**
   * A filter write's version (V): the text `doc` renders and the row's filters as this
   * transaction reads them, owing its settlement to its `retire` job. It first adopts each
   * settlement of the field whose job ended without running it. One whose transaction already
   * wrote the field's version rewrites that version (`#rewrite`).
   */
  async write(doc: Head, text: string): Promise<void> {
    if (doc.search === undefined) return;
    if (await this.#rewrite(doc.field, doc.search, text)) return;
    await this.#adopt(doc.field);
    const db = this.ctx.db;
    const snap = this.ctx.meta.getSnapshotTs();
    const version = await this.#version(doc.search, text, {});
    if (version === null) return;
    await db.insert("searchMarks", {
      field: doc.field,
      ts: db.vars.commitTs,
      snap,
      version,
    });
    await this.#owe(doc.field, snap, false, doc.search);
  }

  /**
   * A deleted row's settlement of `field`'s versions, owed to its `retire` job (D, `gone`), and
   * whether it is owed. A version its own transaction wrote goes with the row, its mark and
   * settlement with it, so the delete settles what stood before that transaction; an author's
   * version already settled that, so the delete then owes nothing, and the versions below stay
   * their own settlements' to delete.
   */
  async gone(field: string, search: Searched): Promise<boolean> {
    const db = this.ctx.db;
    const current = await this.#current(field);
    let owed = current === null;
    if (current !== null) {
      await this.#retire(search.table, [current.version]);
      await db.delete("searchMarks", current._id);
      for await (const duty of db
        .query("searchDuties")
        .withIndex("by_field_and_ts", (q) => q.eq("field", field).eq("ts", db.vars.commitTs))) {
        if (duty.job !== undefined) await this.ctx.scheduler.cancel(duty.job);
        await db.delete("searchDuties", duty._id);
        owed = true;
      }
    }
    if (owed) await this.#owe(field, this.ctx.meta.getSnapshotTs(), true, search);
    return owed;
  }

  /**
   * What deleting one of a field's versions spends with its mark: each read and deleted, either as
   * large as a document may be.
   */
  static readonly MARK: Partial<Usage> = {
    databaseQueries: 2,
    documentsRead: 2,
    documentsWritten: 2,
    bytesRead: 2 * LIMITS.documentBytes,
    bytesWritten: 2 * LIMITS.documentBytes,
  };

  /**
   * What a call of {@link clear} spends beside its marks: the range it reads them by, and the
   * nested call deleting their versions.
   */
  static readonly CLEAR: Partial<Usage> = Meter.plus({ databaseQueries: 1 }, Meter.CALL);

  /**
   * The first `count` versions of `field` the marks name deleted, with the marks, and whether none
   * is left: a reset leaves the field empty, which no version holds, and deletes its settlements
   * itself. One call deletes at most as many as an argument's array holds.
   */
  async clear(field: string, search: Searched, count: number): Promise<boolean> {
    const db = this.ctx.db;
    const take = Math.min(count, LIMITS.arrayItems);
    const marks = await db
      .query("searchMarks")
      .withIndex("by_field_and_ts", (q) => q.eq("field", field))
      .take(take);
    // The versions go before their marks: a refused handle (`moved`) then leaves both standing.
    if (marks.length > 0)
      await this.#retire(
        search.table,
        marks.map(({ version }) => version),
      );
    for (const mark of marks) await db.delete("searchMarks", mark._id);
    return marks.length < take;
  }

  /** {@link SearchedLaw}: a mark taken with its version, and the version {@link OWED}. */
  static readonly TAKEN: Partial<Usage> = {
    databaseQueries: 3,
    documentsRead: 4,
    documentsWritten: 2,
    bytesRead: 2 * LIMITS.documentBytes,
    bytesWritten: 2 * LIMITS.documentBytes,
  };

  /** The call retiring a table's versions: its load, and the reads and writes it takes past them. */
  static readonly CALLED: Partial<Usage> = Meter.plus(Meter.CALL, {
    documentsRead: 4,
    documentsWritten: 2,
    bytesRead: LIMITS.documentBytes,
    bytesWritten: LIMITS.documentBytes,
  });

  static readonly OWED: Partial<Usage> = {
    databaseQueries: 2,
    documentsRead: 2,
    documentsWritten: 1,
    bytesRead: LIMITS.documentBytes,
    bytesWritten: LIMITS.documentBytes,
  };

  readonly #owed = new Map<string, string[]>();

  /** How many more of `table`'s versions the call retiring those owed takes, or none is open. */
  room(table: string): number | undefined {
    const owed = this.#owed.get(table)?.length ?? 0;
    return owed === 0 ? undefined : LIMITS.arrayItems - owed;
  }

  /** Delete the first `count` marks of `field`, owing their versions to {@link retired}. */
  async take(field: string, search: Searched, count: number): Promise<number> {
    const marks = await this.ctx.db
      .query("searchMarks")
      .withIndex("by_field_and_ts", (q) => q.eq("field", field))
      .take(count);
    const owed = this.#owed.get(search.table) ?? [];
    this.#owed.set(search.table, owed);
    for (const mark of marks) {
      owed.push(mark.version);
      await this.ctx.db.delete("searchMarks", mark._id);
    }
    return marks.length;
  }

  async retired(): Promise<void> {
    for (const [table, versions] of this.#owed)
      if (versions.length > 0) await this.#retire(table, versions);
    this.#owed.clear();
  }

  /**
   * The settlement `id` owes, run once: by its job, or by its adopter once its job ended. A
   * settlement already run is gone, and runs nothing. A stale view older than this transaction's
   * settles nothing, and its job then ends unsettled, to be adopted. Answers the field when its
   * row's deletion's pass waits for this settlement (a deletion's own, or one the pass found owed),
   * settled or not: the pass's wait ends on this job's end either way.
   */
  async retire(id: Id<"searchDuties">): Promise<string | undefined> {
    const duty = await this.ctx.db.get("searchDuties", id);
    if (duty === null) return undefined;
    await this.#settle(duty);
    return duty.gone || duty.waited === true ? duty.field : undefined;
  }

  /**
   * Runs the settlement `duty` owes and deletes it, unless a stale view older than this
   * transaction's answers it: then it writes nothing, and answers false.
   */
  async #settle(duty: Doc<"searchDuties">): Promise<boolean> {
    const settlement = await this.ctx.runQuery(
      internal.sequencer.settlement,
      { field: duty.field, ts: Search.committed(duty.ts) },
      { useStaleSnapshot: true },
    );
    if (this.#stale(settlement.snap)) return false;
    await this.#apply(duty.search, settlement);
    await this.ctx.db.delete("searchDuties", duty._id);
    return true;
  }

  async #apply(search: Searched, settlement: Settlement): Promise<void> {
    if (settlement.drop !== null) await this.#retire(search.table, [settlement.drop]);
    for (const mark of settlement.release)
      if ((await this.ctx.db.get("searchMarks", mark)) !== null)
        await this.ctx.db.delete("searchMarks", mark);
  }

  /**
   * A deleted row's searched text `field` settled ({@link Collect}): each settlement it owes run,
   * adopted once its job ended, before the pass clears every version its marks still name. It
   * reads what it settles in its own transaction, as the pass's slices do. Answers false, settling
   * no more, while a settlement's job may still run, marking it `waited`: that job's `retire`
   * reads its duty, so it wakes the pass, or meets this write.
   */
  async collect(field: string): Promise<boolean> {
    const db = this.ctx.db;
    const snap = this.ctx.meta.getSnapshotTs();
    for await (const duty of db
      .query("searchDuties")
      .withIndex("by_field_and_ts", (q) => q.eq("field", field))) {
      if (!(await Search.#ended(db, duty))) {
        if (duty.waited !== true) await db.patch("searchDuties", duty._id, { waited: true });
        return false;
      }
      const ts = Search.committed(duty.ts);
      await this.#apply(duty.search, await Search.settlement(db, snap, { field, ts }));
      await db.delete("searchDuties", duty._id);
    }
    return true;
  }

  /**
   * Whether the version at `ts` of `field`, a hit of a search over the versions, counts (rule R):
   * its mark stands and no newer mark does. A version whose mark is gone is being deleted.
   */
  static async selected(this: void, db: QueryCtx["db"], field: string, ts: bigint) {
    if ((await Search.#mark(db, field, ts)) === null) return false;
    const newer = await db
      .query("searchMarks")
      .withIndex("by_field_and_ts", (q) => q.eq("field", field).gt("ts", ts))
      .first();
    return newer === null;
  }

  /**
   * What the settlement of the version at `ts` of `field` deletes (D), read on a stale view
   * at `snap`: the version nearest below it, or below a delete's stamp, with its mark. A version
   * whose mark is gone was deleted, with the mark, by its successor.
   */
  static async settlement(
    this: void,
    db: QueryCtx["db"],
    snap: bigint,
    { field, ts }: { field: string; ts: bigint },
  ): Promise<Settlement> {
    const below = await Search.nearest(db, field, ts);
    return { snap, drop: below?.version ?? null, release: below === null ? [] : [below._id] };
  }

  /** The settlements of `field` whose jobs ended without running them. */
  static async ended(this: void, db: QueryCtx["db"], field: string): Promise<Id<"searchDuties">[]> {
    const ended: Id<"searchDuties">[] = [];
    for await (const duty of db
      .query("searchDuties")
      .withIndex("by_field_and_ts", (q) => q.eq("field", field)))
      if (await Search.#ended(db, duty)) ended.push(duty._id);
    return ended;
  }

  /**
   * Whether `duty`'s job ended, so it never runs the settlement: it failed, was cancelled, or
   * succeeded on a stale view, leaving the duty (Convex commits a mutation's `success` with its
   * writes, and collects an ended job's document after its retention, which ends it too).
   */
  static async #ended(this: void, db: QueryCtx["db"], duty: Doc<"searchDuties">) {
    const job = duty.job === undefined ? null : await db.system.get(duty.job);
    const state = job?.state.kind;
    return state !== "pending" && state !== "inProgress";
  }

  /**
   * The version of `field` nearest below `ts`. Read below a transaction's own snapshot,
   * it meets no mark a racing transaction inserts.
   */
  static async nearest(this: void, db: QueryCtx["db"], field: string, ts: bigint) {
    return await db
      .query("searchMarks")
      .withIndex("by_field_and_ts", (q) => q.eq("field", field).lt("ts", ts))
      .order("desc")
      .first();
  }

  static async #mark(this: void, db: QueryCtx["db"], field: string, ts: bigint) {
    return await db
      .query("searchMarks")
      .withIndex("by_field_and_ts", (q) => q.eq("field", field).eq("ts", ts))
      .unique();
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
    for (const id of view.duties) {
      const duty = await this.ctx.db.get("searchDuties", id);
      if (duty !== null && !(await this.#settle(duty))) return;
    }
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
    await this.revive(duty);
  }

  /**
   * Schedules `duty`'s `retire` with this call's handles, in place of a job of it whose handles a
   * deploy moved (`Owed`).
   */
  async revive(duty: Id<"searchDuties">): Promise<void> {
    const job = await this.ctx.scheduler.runAfter(0, internal.sequencer.retire, {
      duty,
      ...(this.handles === undefined ? {} : { handles: this.handles }),
    });
    await this.ctx.db.patch("searchDuties", duty, { job });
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

  /**
   * The version of `field` this transaction wrote, if any: its mark's `ts` is the transaction's
   * commit timestamp, which an index range holds as the greatest int64 until it commits
   * ({@link Written}), so it is never a committed mark.
   */
  async #current(field: string): Promise<Mark | null> {
    const db = this.ctx.db;
    return await db
      .query("searchMarks")
      .withIndex("by_field_and_ts", (q) => q.eq("field", field).eq("ts", db.vars.commitTs))
      .unique();
  }

  /**
   * Whether this transaction already wrote `field`'s version, which then holds `text` and the
   * filters as the transaction now reads them: a push runs its records as calls of one
   * transaction, and a field takes one version, one mark and one settlement a transaction. The
   * mark and settlement stand: the version still holds what the first writer's snapshot held.
   */
  async #rewrite(field: string, search: Searched, text: string): Promise<boolean> {
    const current = await this.#current(field);
    if (current === null) return false;
    await this.#version(search, text, { replace: current.version });
    return true;
  }

  async #version(
    search: Searched,
    text: string,
    { drop, replace }: { drop?: string; replace?: string },
  ) {
    if (this.handles === undefined) return null;
    const { table, id, field } = search;
    const written = await this.#call(this.handles.version, {
      table,
      id,
      field,
      text,
      ...(drop === undefined ? {} : { drop }),
      ...(replace === undefined ? {} : { replace }),
    });
    return written;
  }

  async #retire(table: string, versions: string[]): Promise<void> {
    if (this.handles !== undefined) await this.#call(this.handles.retire, { table, versions });
  }

  /**
   * An app mutation run by `handle`. A handle whose function a deploy removed is refused typed
   * (`moved`); any other failure is the mutation's own, a row's data its insert refuses, and fails
   * the call as it is. Convex refuses such a handle before the callee runs (convex-backend
   * `crates/model/src/components/handles.rs`, `function_handle_not_found`), as a catchable error
   * whose text is its whole message, matched as a part of it in case a release adds to it. A
   * refusal so worded that this misses fails its batch as any other failure does: the driver
   * shrinks it to one record, whose refusal fails the same way and leaves it queued for the next
   * term (`Driver`), so it costs each queued record two failed calls a term, never a loop.
   */
  async #call<Handle extends Handles[keyof Handles]>(
    handle: Handle,
    ...args: OptionalRestArgs<Handle>
  ): Promise<FunctionReturnType<Handle>> {
    try {
      return await this.ctx.runMutation(handle, ...args);
    } catch (error) {
      if (!(error instanceof Error) || !error.message.includes("Function handle not found"))
        throw error;
      throw new ConvexError({
        code: "EMBEDDED_DEFINITION",
        message: `sequencer: the search versions function ${handle} names no function of this deployment`,
      });
    }
  }

  /** Whether `error` refused a handle a deploy moved (`#call`): the call ran nothing. */
  static moved(this: void, error: unknown): boolean {
    return error instanceof ConvexError && record(error.data)?.code === "EMBEDDED_DEFINITION";
  }
}
