import type { Infer, Value } from "convex/values";

import { CURRENT_WIRE_CONTRACT_ID } from "../contract/wire";
import { EmbeddedInadmissibleError, EmbeddedInvalidArgumentError } from "../lib/error";
import { Limit, type Metric, type Usage } from "../lib/limit";
import { internal } from "./_generated/api";
import { Kept } from "./kept";
import { Meter } from "./meter";
import { Plan, type Planned } from "./plan";
import type { declaredValidator } from "./schema";
import { Hosted } from "./sequenced/hosted";
import { type Handles, Search } from "./sequenced/search";
import type { Doc, Id, MutationCtx, QueryCtx } from "./server";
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
 * Every table holding state a wire contract wrote, heads first, so a field a slice has begun reads
 * as gone to every path that finds it by its head, its value kept as it goes (`Kept`). The rows a
 * contract does not shape stay: a row's lineage (`insertions`, `mints`, `minters`, and its lineage
 * in `rendered`), the revisions, the deployment's secret (`keys`), the row-sync era and the
 * driver's row (`sequencers`).
 */
const CLEARED = [
  "heads",
  "plans",
  "searchDuties",
  "searchMarks",
  "rendered",
  "floors",
  "sweeps",
  "detached",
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
   * stalled: every slice after it places by the release whose call this is ({@link DeclaredLaw}),
   * spending half what the one that failed could ({@link Cost}).
   */
  static async revive(
    this: void,
    ctx: MutationCtx,
    handles: Handles | undefined,
    declared: Declared,
  ): Promise<void> {
    const row = await ctx.db.query("contracts").first();
    if (row === null || !row.resetting) return;
    if (await Reset.stalled(ctx.db)) {
      await ctx.db.patch("contracts", row._id, { halved: (row.halved ?? 0) + 1 });
      await Reset.start(ctx, handles, declared);
    } else await ctx.db.patch("contracts", row._id, { declared });
  }

  /**
   * One slice; the last stamps the state current. Each table is walked by one query, deleting as
   * it reads: a query begun again after deletes in the same transaction would scan again every row
   * they removed. A slice's first step runs whatever it costs, so every slice moves the reset on;
   * every later one runs only while the meter holds back what it spends ({@link Cost}): a keep or
   * a write the most one before it of the slice spent, and a keep's or a plan's writes exactly.
   */
  async step(): Promise<void> {
    const ctx = this.ctx;
    const row = await ctx.db.query("contracts").first();
    if (row === null || !row.resetting) return;
    const meter = new Meter(ctx);
    const kept = new Kept(ctx);
    let fresh = true;
    const spared = Reset.#spared(await meter.residual(), row.halved ?? 0);
    const holds = async (need: Partial<Usage>): Promise<boolean> =>
      fresh ||
      (await meter.shortfall(Meter.plus(Meter.plus(Meter.STEP, spared), need))) === undefined;
    if (row.restoring !== CURRENT_WIRE_CONTRACT_ID) {
      const search = new Search(ctx, this.handles);
      let most: Partial<Usage> = {};
      for await (const head of ctx.db.query("heads")) {
        if (!(await holds(most)) || !(await Reset.#searched(meter, search, head)))
          return await this.#next();
        const before = await meter.used();
        const value = await this.#keepable(kept, head);
        if (value !== undefined) {
          const json = Kept.json(value);
          if (!(await holds(Kept.need(json)))) return await this.#next();
          await kept.keep(head, json);
        }
        await ctx.db.delete("heads", head._id);
        most = Meter.most(most, before, await meter.used());
        fresh = false;
      }
      for (const table of CLEARED.slice(1))
        for await (const doc of Reset.#query(ctx.db, table)) {
          if (!(await Reset.#searched(meter, search, doc))) return await this.#next();
          // The row a detached marker names is gone: no reset places its value again.
          if (table === "detached" && "field" in doc) await kept.drop(doc.field);
          await ctx.db.delete(table, doc._id);
          fresh = false;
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
    let most: Partial<Usage> = {};
    for await (const header of kept.open(attempt)) {
      if (!fresh && (await meter.spent())) return await this.#next();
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
        fresh = false;
        continue;
      }
      const search = target.searched ? { table, id: rowId, field: name } : undefined;
      if (!(await kept.planning(header.ref))) {
        if (!(await holds({ bytesRead: header.bytes ?? 0 }))) return await this.#next();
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
          fresh = false;
          continue;
        }
        if (writes.length === 0) await kept.start(header, target.kind, search);
        const bytes = writes.reduce((sum, write) => sum + write.changes.length, 0);
        if (!(await holds({ bytesWritten: bytes, documentsWritten: writes.length })))
          return await this.#next();
        await kept.plan(header.ref, writes);
        fresh = false;
      }
      for await (const write of kept.planned(header.ref)) {
        if (!(await holds(search === undefined ? most : Meter.plus(most, Meter.CALL))))
          return await this.#next();
        const before = await meter.used();
        await kept.place(header, target.kind, search, write, this.handles);
        most = Meter.most(most, before, await meter.used());
        fresh = false;
      }
      await kept.drop(header.ref);
    }
    await ctx.db.replace("contracts", row._id, {
      wire: CURRENT_WIRE_CONTRACT_ID,
      resetting: false,
    });
  }

  /** What a slice after `halved` failures leaves unspent of `left`, what it began with. */
  static #spared(this: void, left: Usage, halved: number): Partial<Usage> {
    const spared: Partial<Record<Metric, number>> = {};
    for (const metric of Limit.METRICS) spared[metric] = left[metric] - left[metric] / 2 ** halved;
    return spared;
  }

  async #next(): Promise<void> {
    await Reset.start(this.ctx, this.handles);
  }

  /**
   * The value to keep as `head` goes ({@link KeptLaw}), or none: for a field whose row's deletion
   * is collecting it, whose value kept unplaced goes with it; and one whose kept value a restore
   * under way is placing, which is placed again from its start.
   */
  async #keepable(kept: Kept, head: Doc<"heads">): Promise<Value | undefined> {
    if (head.table === undefined) return undefined;
    const db = this.ctx.db;
    const detached = await db
      .query("detached")
      .withIndex("by_field", (q) => q.eq("field", head.field))
      .first();
    if (detached !== null) {
      await kept.drop(head.field);
      return undefined;
    }
    const header = await kept.header(head.field);
    if (header !== null && header.tried === "") return undefined;
    return await kept.render(head);
  }

  /**
   * Whether the slice may delete `doc`, its versions gone first when it is a head or a settlement
   * naming a searched copy: a mark left once both are gone names a version already deleted.
   */
  static async #searched(
    this: void,
    meter: Meter,
    search: Search,
    doc: Doc<Cleared>,
  ): Promise<boolean> {
    if (await meter.spent()) return false;
    if (!("search" in doc) || doc.search === undefined || !("field" in doc)) return true;
    if (!(await meter.reserve(Meter.CALL))) return false;
    await search.clear(doc.field, doc.search);
    return true;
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
