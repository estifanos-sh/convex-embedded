import type { Infer, Value } from "convex/values";

import { CURRENT_WIRE_CONTRACT_ID } from "../contract/wire";
import { EmbeddedInadmissibleError, EmbeddedInvalidArgumentError } from "../lib/error";
import { internal } from "./_generated/api";
import { Kept } from "./kept";
import { Meter } from "./meter";
import { Plan, type Planned } from "./plan";
import type { declaredValidator } from "./schema";
import { Hosted } from "./sequenced/hosted";
import { type Handles, Search } from "./sequenced/search";
import type { Doc, Id, MutationCtx, QueryCtx } from "./server";
import { Slice } from "./slice";
import type { Passed } from "../../../../docs/spec/search/handles.yaml";
import type {
  Cost,
  Declared as DeclaredLaw,
  Kept as KeptLaw,
  Restored,
  Slices,
  Undeclared,
  Unplaced,
} from "../../../../docs/spec/sync/reset.md";

/**
 * The collaborative fields a release's schema declares ({@link DeclaredLaw}), as the latest
 * `reset` call wrote them on the stamp.
 */
export type Declared = Infer<typeof declaredValidator>;

/**
 * Every table holding state a wire contract wrote: detached markers first, each with its field's
 * head and kept value, which its row's deletion was collecting; then heads, so a field a slice has
 * begun reads as gone to every path that finds it by its head, its value kept as it goes (`Kept`).
 * The rows a contract does not shape stay: a row's lineage (`insertions`, `mints`, `minters`, and
 * its lineage in `rendered`), the revisions, the deployment's secret (`keys`), the row-sync era and
 * the driver's row (`sequencers`).
 */
const CLEARED = [
  "detached",
  "heads",
  "plans",
  "searchDuties",
  "searchMarks",
  "rendered",
  "floors",
  "sweeps",
  "owed",
  "snapshots",
  "pins",
  "queueNames",
  "queue",
  "records",
  "placements",
  "logPages",
  "versions",
  "tracks",
  "folds",
  "foldSpaces",
  "ids",
  "pageRetirements",
  "orderPages",
  "viewPages",
  "admissions",
  "receipts",
  "ancestry",
  "members",
  "pages",
  "redemptions",
  "uploads",
  "passes",
  "joinFields",
  "joinCheckpoints",
  "joinRows",
  "joinValues",
  "joinParts",
  "joinEffects",
  "joins",
] as const;

type Cleared = (typeof CLEARED)[number];

/**
 * The reset of the component's state to the wire contract this build speaks ({@link Slices}): metered slices, each a mutation that deletes what its meter allows and schedules the
 * next, until no table it clears holds a row. A slice that stops inside a table leaves the rest for
 * the next to find by the same read, so no cursor is kept, and a release that lands while it runs
 * changes nothing but the contract its last slice stamps. Once nothing is left to clear, the
 * slices place each kept value again ({@link Restored}), the stamp naming the contract whose code
 * restores, so a release landing then clears what an older one restored, keeping it again: each
 * value planned once ({@link Restored}), or refused before any write when no write places it
 * ({@link Unplaced}) or the release declares no such field ({@link Undeclared}). The stamp names
 * the slice scheduled
 * (`job`), so a call that finds that slice failed schedules another. Each slice deletes a searched
 * text's versions through the `handles` the call that scheduled it was handed ({@link Passed}), never through any the state it clears names.
 */
export class Reset {
  constructor(
    private readonly ctx: MutationCtx,
    private readonly handles: Handles | undefined,
  ) {}

  /** Whether no table the reset clears holds a row, and no value is kept to place: one read of each. */
  static async empty(this: void, db: QueryCtx["db"]): Promise<boolean> {
    for (const table of CLEARED) if ((await Reset.#first(db, table)) !== null) return false;
    return (await Kept.untried(db)) === null;
  }

  /**
   * Schedules the next slice, naming it on the stamp beside `declared`, the fields a release's
   * `reset` call handed, when one did.
   */
  static async start(
    this: void,
    ctx: MutationCtx,
    handles: Handles | undefined,
    declared?: Declared,
  ): Promise<void> {
    const row = await ctx.db.query("contracts").first();
    if (row === null) return;
    const job = await ctx.scheduler.runAfter(
      0,
      internal.contracts.step,
      handles === undefined ? {} : { handles },
    );
    await ctx.db.patch("contracts", row._id, {
      job,
      ...(declared === undefined ? {} : { declared }),
    });
  }

  /**
   * Whether the reset runs with no slice to run next: the one the stamp names failed, was
   * canceled, or is gone. A query reading it is run again when that slice's state moves.
   */
  static async stalled(this: void, db: QueryCtx["db"]): Promise<boolean> {
    const row = await db.query("contracts").first();
    if (row === null || !row.resetting) return false;
    const job = row.job === undefined ? null : await db.system.get(row.job);
    return job === null || (job.state.kind !== "pending" && job.state.kind !== "inProgress");
  }

  /**
   * Writes `declared` on the stamp of a reset under way, and schedules a slice again when it has
   * stalled: every slice after it places by the release whose call this is ({@link DeclaredLaw}).
   */
  static async revive(
    this: void,
    ctx: MutationCtx,
    handles: Handles | undefined,
    declared: Declared,
  ): Promise<void> {
    const row = await ctx.db.query("contracts").first();
    if (row === null || !row.resetting) return;
    if (await Reset.stalled(ctx.db)) await Reset.start(ctx, handles, declared);
    else await ctx.db.patch("contracts", row._id, { declared });
  }

  /**
   * One slice; the last stamps the state current. Each table is walked by one query, deleting as
   * it reads: a query begun again after deletes in the same transaction would scan again every row
   * they removed. Every step runs while the slice holds back what it spends ({@link Cost}): a keep
   * or a write the most a step before it of the slice spent, a keep's or a plan's writes exactly.
   */
  async step(): Promise<void> {
    const ctx = this.ctx;
    const row = await ctx.db.query("contracts").first();
    if (row === null || !row.resetting) return;
    const meter = new Meter(ctx);
    const slice = new Slice(meter);
    const kept = new Kept(ctx);
    if (row.restoring !== CURRENT_WIRE_CONTRACT_ID) {
      const search = new Search(ctx, this.handles);
      for await (const marker of ctx.db.query("detached")) {
        if (!(await slice.room())) return await this.#next();
        await kept.drop(marker.field);
        const head = await ctx.db
          .query("heads")
          .withIndex("by_field", (q) => q.eq("field", marker.field))
          .unique();
        if (head !== null) {
          if (!(await Reset.#searched(meter, search, head))) return await this.#next();
          await ctx.db.delete("heads", head._id);
        }
        await ctx.db.delete("detached", marker._id);
        await slice.moved();
      }
      for await (const head of ctx.db.query("heads")) {
        if (!(await slice.holds()) || !(await Reset.#searched(meter, search, head)))
          return await this.#next();
        const moved = await slice.run(async () => {
          const keeping = await this.#keepable(kept, head);
          if (keeping !== undefined) {
            const json = Kept.json(keeping.value);
            if (!(await slice.holds(Kept.need(json)))) return false;
            await kept.keep(head, json, keeping.held);
          }
          await ctx.db.delete("heads", head._id);
          return true;
        });
        if (!moved) return await this.#next();
      }
      for (const table of CLEARED.slice(2))
        for await (const doc of Reset.#query(ctx.db, table)) {
          if (!(await slice.room()) || !(await Reset.#searched(meter, search, doc)))
            return await this.#next();
          await ctx.db.delete(table, doc._id);
          await slice.moved();
        }
      await ctx.db.patch("contracts", row._id, { restoring: CURRENT_WIRE_CONTRACT_ID });
    }
    const declared = new Map<string, Map<string, Declared[number]>>();
    for (const field of row.declared ?? []) {
      const fields = declared.get(field.table) ?? new Map<string, Declared[number]>();
      fields.set(field.field, field);
      declared.set(field.table, fields);
    }
    const attempt = await Kept.attempt(ctx.db);
    for await (const header of kept.open(attempt)) {
      if (!(await slice.room())) return await this.#next();
      const { table, rowId, name } = header;
      const target = name === undefined ? undefined : declared.get(table ?? "")?.get(name);
      if (
        target === undefined ||
        table === undefined ||
        rowId === undefined ||
        name === undefined
      ) {
        await kept.refuse(
          header,
          attempt,
          "EMBEDDED_INVALID_ARGUMENT",
          `the release declares no collaborative field ${table ?? ""}.${name ?? ""}`,
        );
        await slice.moved();
        continue;
      }
      const search = target.searched ? { table, id: rowId, field: name } : undefined;
      if (!(await kept.planning(header.ref))) {
        if (!(await slice.holds({ bytesRead: header.bytes ?? 0 }))) return await this.#next();
        const planned = await slice.run(async () => {
          let writes: Planned[];
          try {
            const writer = new Hosted(header.ref, target.kind).writer;
            writes = Plan.of(await kept.read(header), target.kind, writer, header.clock ?? 0);
          } catch (error) {
            if (
              !(
                error instanceof EmbeddedInadmissibleError ||
                error instanceof EmbeddedInvalidArgumentError
              )
            )
              throw error;
            await kept.refuse(header, attempt, error.code, error.message);
            return false;
          }
          if (writes.length === 0) await kept.start(header, target.kind, search);
          const bytes = writes.reduce((sum, write) => sum + write.changes.length, 0);
          if (!(await slice.holds({ bytesWritten: bytes, documentsWritten: writes.length })))
            return undefined;
          await kept.plan(header.ref, writes);
          return true;
        });
        if (planned === undefined) return await this.#next();
        if (!planned) continue;
      }
      for await (const write of kept.planned(header.ref)) {
        if (!(await slice.holds(search === undefined ? {} : Meter.CALL))) return await this.#next();
        await slice.run(
          async () => await kept.place(header, target.kind, search, write, this.handles),
        );
      }
      await kept.drop(header.ref);
    }
    await ctx.db.replace("contracts", row._id, {
      wire: CURRENT_WIRE_CONTRACT_ID,
      resetting: false,
    });
  }

  async #next(): Promise<void> {
    await Reset.start(this.ctx, this.handles);
  }

  /**
   * The value to keep as `head` goes ({@link KeptLaw}) and whether a value is kept for its field
   * already, or none for a field whose kept value a restore under way is placing, which is placed
   * again from its start.
   */
  async #keepable(
    kept: Kept,
    head: Doc<"heads">,
  ): Promise<{ readonly value: Value; readonly held: boolean } | undefined> {
    if (head.table === undefined) return undefined;
    const header = await kept.header(head.field);
    if (header !== null && header.tried === "") return undefined;
    const value = await kept.render(head);
    return value === undefined ? undefined : { value, held: header !== null };
  }

  /**
   * Whether the slice may delete `doc`, its versions gone first when it is a head or a settlement
   * naming a searched copy, as many a call as the meter holds: a mark left once both are gone
   * names a version already deleted.
   */
  static async #searched(
    this: void,
    meter: Meter,
    search: Search,
    doc: Doc<Cleared>,
  ): Promise<boolean> {
    if (await meter.spent()) return false;
    if (!("search" in doc) || doc.search === undefined || !("field" in doc)) return true;
    for (;;) {
      const count = await meter.count(Search.MARK, Meter.plus(Meter.STEP, Search.CLEAR));
      if (count === 0) return false;
      if (await search.clear(doc.field, doc.search, count)) return true;
    }
  }

  /**
   * The rows of `table` the reset clears: of `rendered` only a field's parts and starts
   * (`by_ref_and_part` from the least `ref`, which a row's lineage lacks).
   */
  static #query(
    this: void,
    db: QueryCtx["db"],
    table: Cleared,
  ): AsyncIterable<Doc<Cleared> & { _id: Id<Cleared> }> {
    if (table === "rendered")
      return db.query("rendered").withIndex("by_ref_and_part", (q) => q.gte("ref", ""));
    return db.query(table);
  }

  static async #first(
    this: void,
    db: QueryCtx["db"],
    table: Cleared,
  ): Promise<(Doc<Cleared> & { _id: Id<Cleared> }) | null> {
    if (table === "rendered")
      return await db
        .query("rendered")
        .withIndex("by_ref_and_part", (q) => q.gte("ref", ""))
        .first();
    return await db.query(table).first();
  }
}
