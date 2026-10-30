import { type Infer, v, type Value } from "convex/values";

import { CURRENT_WIRE_CONTRACT_ID } from "../contract/wire";
import {
  EmbeddedInadmissibleError,
  EmbeddedInvalidArgumentError,
  EmbeddedInvariantError,
} from "../lib/error";
import { Limit, type Usage } from "../lib/limit";
import { DocumentSize } from "../lib/size";
import { internal } from "./_generated/api";
import { type Header, Kept } from "./kept";
import { Meter } from "./meter";
import { Plan, type Planned } from "./plan";
import type { declaredValidator } from "./schema";
import { Bytes } from "./sequenced/bytes";
import { Hosted } from "./sequenced/hosted";
import { type Handles, Search } from "./sequenced/search";
import { Store } from "./sequenced/store";
import type { Doc, Id, MutationCtx, QueryCtx } from "./server";
import { Slice } from "./slice";
import type { Passed } from "../../../../docs/spec/search/handles.yaml";
import type {
  Cost,
  Declared as DeclaredLaw,
  Kept as KeptLaw,
  Planned as PlannedLaw,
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
 * A value's plan a slice made and could not write, which it hands the next to write first
 * ({@link PlannedLaw}): no plan is made twice.
 */
export const handedValidator = v.object({
  ref: v.string(),
  writes: v.array(v.object({ changes: v.bytes(), clock: v.number(), minted: v.number() })),
});
export type Handed = Infer<typeof handedValidator>;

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
   * `reset` call handed, when one did; `handed`, a plan the slice before could not write.
   */
  static async start(
    this: void,
    ctx: MutationCtx,
    handles: Handles | undefined,
    declared?: Declared,
    handed?: Handed,
  ): Promise<void> {
    const row = await ctx.db.query("contracts").first();
    if (row === null) return;
    const job = await ctx.scheduler.runAfter(0, internal.contracts.step, {
      ...(handles === undefined ? {} : { handles }),
      ...(handed === undefined ? {} : { handed }),
    });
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
   * they removed. Every step starts only while the slice holds back what a count read before it
   * says it spends ({@link Cost}); one that a slice which has moved nothing cannot hold back
   * refuses its value or ends the slice failed, never scheduling the next. `handed` is the plan a
   * slice before made and could not write, which this one writes first.
   */
  async step(handed?: Handed): Promise<void> {
    const ctx = this.ctx;
    const row = await ctx.db.query("contracts").first();
    if (row === null || !row.resetting) return;
    const slice = new Slice(new Meter(ctx), Store.size(row));
    try {
      await this.#slice(row, slice, handed);
    } finally {
      slice.report();
    }
  }

  async #slice(row: Doc<"contracts">, slice: Slice, handed: Handed | undefined): Promise<void> {
    const ctx = this.ctx;
    const kept = new Kept(ctx);
    if (row.restoring !== CURRENT_WIRE_CONTRACT_ID) {
      const search = new Search(ctx, this.handles);
      for await (const marker of ctx.db.query("detached")) {
        const header = await kept.header(marker.field);
        const head = await ctx.db
          .query("heads")
          .withIndex("by_field", (q) => q.eq("field", marker.field))
          .unique();
        if (head !== null && !(await Reset.#searched(slice, search, head)))
          return await this.#defer(slice);
        await slice.begin();
        const need = Meter.plus(
          Kept.dropping(header),
          Meter.plus(Reset.#gone(head), Reset.#gone(marker)),
        );
        if (!(await slice.admits(need))) return await this.#defer(slice);
        await slice.run("detached", need, async () => {
          if (header !== null) await kept.drop(marker.field);
          if (head !== null) await ctx.db.delete("heads", head._id);
          await ctx.db.delete("detached", marker._id);
        });
      }
      for await (const head of ctx.db.query("heads")) {
        const header = head.table === undefined ? null : await kept.header(head.field);
        if (!(await Reset.#searched(slice, search, head))) return await this.#defer(slice);
        await slice.begin();
        const need = Kept.keeping(head, header);
        // A slice's first keep runs whatever it costs: a merged value past the line renders.
        if (slice.moved && (need === undefined || !(await slice.admits(need))))
          return await this.#next();
        await slice.run("keep", need ?? {}, async () => {
          const keeping = await this.#keepable(kept, head, header);
          if (keeping !== undefined) await kept.keep(head, Kept.json(keeping.value), keeping.held);
          await ctx.db.delete("heads", head._id);
        });
      }
      for (const table of CLEARED.slice(2))
        for await (const doc of Reset.#query(ctx.db, table)) {
          if (!(await Reset.#searched(slice, search, doc))) return await this.#defer(slice);
          await slice.begin();
          const need = Reset.#gone(doc);
          if (!(await slice.admits(need))) return await this.#defer(slice);
          await slice.run("delete", need, async () => await ctx.db.delete(table, doc._id));
        }
      await slice.begin();
      const restoring = Meter.plus(Slice.again(Store.size(row)), {
        documentsWritten: 1,
        bytesWritten: Store.size({ ...row, restoring: CURRENT_WIRE_CONTRACT_ID }),
      });
      await slice.run(
        "restoring",
        restoring,
        async () =>
          await ctx.db.patch("contracts", row._id, { restoring: CURRENT_WIRE_CONTRACT_ID }),
      );
    }
    const declared = new Map<string, Map<string, Declared[number]>>();
    for (const field of row.declared ?? []) {
      const fields = declared.get(field.table) ?? new Map<string, Declared[number]>();
      fields.set(field.field, field);
      declared.set(field.table, fields);
    }
    const attempt = await Kept.attempt(ctx.db);
    for await (const header of kept.open(attempt)) {
      const { table, rowId, name } = header;
      const target = name === undefined ? undefined : declared.get(table ?? "")?.get(name);
      if (
        target === undefined ||
        table === undefined ||
        rowId === undefined ||
        name === undefined
      ) {
        const message = `the release declares no collaborative field ${table ?? ""}.${name ?? ""}`;
        if (
          !(await this.#refuse(slice, kept, header, attempt, "EMBEDDED_INVALID_ARGUMENT", message))
        )
          return await this.#defer(slice);
        continue;
      }
      const search = target.searched ? { table, id: rowId, field: name } : undefined;
      if (!(await kept.planning(header.ref)) && (await kept.head(header)) === null) {
        const planned = await this.#plan(slice, kept, header, attempt, target, handed);
        if (planned === "refused") continue;
        if (planned === undefined) return await this.#defer(slice);
        if (planned !== "planned") return await this.#next(planned);
      }
      if ((await kept.head(header)) === null) {
        const shared = await kept.shared();
        await slice.begin();
        const starting = Kept.starting(header, shared);
        if (!(await slice.admits(starting))) return await this.#defer(slice);
        await slice.run("start", starting, async () => {
          await kept.start(header, target.kind, search);
        });
      }
      for await (const write of kept.planned(header.ref)) {
        const head = await kept.head(header);
        if (head === null) throw new EmbeddedInvariantError("reset: a started field's head");
        await slice.begin();
        const changes = write.changes.byteLength;
        const need = Kept.placing(header, head, write, search !== undefined);
        if (need === undefined || !slice.places(changes) || !(await slice.admits(need))) {
          if (slice.moved) return await this.#next();
          throw new EmbeddedInvariantError("reset: a fresh slice holds back no write of a value");
        }
        const doc = head;
        await slice.run(
          "place",
          need,
          async () => await kept.place(header, target.kind, write, this.handles, doc),
          (runs) => ({ changes, runs }),
        );
      }
      await slice.begin();
      const dropping = Kept.dropping(header);
      if (!(await slice.admits(dropping))) return await this.#defer(slice);
      await slice.run("drop", dropping, async () => await kept.drop(header.ref));
    }
    await ctx.db.replace("contracts", row._id, {
      wire: CURRENT_WIRE_CONTRACT_ID,
      resetting: false,
    });
  }

  /**
   * Plan the value `header` keeps once ({@link Planned}), or take the plan `handed` holds for it,
   * and hold its writes: `planned` once they are held, or once a value its kind's empty one holds
   * is started; `refused` when none places it ({@link Unplaced}); the plan when this slice cannot
   * hold it, for the next to hold first; or nothing when it cannot plan.
   */
  async #plan(
    slice: Slice,
    kept: Kept,
    header: Header,
    attempt: string,
    target: Declared[number],
    handed: Handed | undefined,
  ): Promise<"planned" | "refused" | Handed | undefined> {
    const refusal = DocumentSize.refusal(header.bytes ?? 0);
    if (refusal !== undefined)
      return (await this.#refuse(slice, kept, header, attempt, "EMBEDDED_INADMISSIBLE", refusal))
        ? "refused"
        : undefined;
    let planned: Planned[] | "refused" | undefined =
      handed?.ref === header.ref
        ? handed.writes.map(({ changes, clock, minted }) => ({
            changes: Bytes.of(changes),
            clock,
            minted,
          }))
        : undefined;
    if (planned === undefined) {
      await slice.begin();
      const need = Meter.plus(
        Kept.reading(header),
        Meter.plus(Slice.WHOLE, Slice.again(Store.size(header))),
      );
      if (!(await slice.admits(need))) return undefined;
      planned = await slice.run("plan", need, async () => {
        try {
          const writer = new Hosted(header.ref, target.kind).writer;
          return Plan.of(await kept.read(header), target.kind, writer, header.clock ?? 0);
        } catch (error) {
          if (
            !(
              error instanceof EmbeddedInadmissibleError ||
              error instanceof EmbeddedInvalidArgumentError
            )
          )
            throw error;
          await kept.refuse(header, attempt, error.code, error.message);
          return "refused";
        }
      });
    }
    if (planned === "refused") return "refused";
    if (planned.length === 0) return "planned";
    const writes = planned;
    const held = Kept.writing(header.ref, writes);
    const past = Limit.METRICS.find((metric) => (held[metric] ?? 0) > (Slice.FRESH[metric] ?? 0));
    if (past !== undefined)
      return (await this.#refuse(
        slice,
        kept,
        header,
        attempt,
        "EMBEDDED_INADMISSIBLE",
        Limit.text(past),
      ))
        ? "refused"
        : undefined;
    await slice.begin();
    if (!(await slice.admits(held))) {
      if (!slice.moved)
        throw new EmbeddedInvariantError("reset: a fresh slice holds back no plan of a value");
      return {
        ref: header.ref,
        writes: writes.map(({ changes, clock, minted }) => ({
          changes: Bytes.buffer(changes),
          clock,
          minted,
        })),
      };
    }
    await slice.run("hold", held, async () => await kept.plan(header.ref, writes));
    return "planned";
  }

  /**
   * Refuse the value `header` keeps, `code`, for `attempt` ({@link Unplaced}), as a step: whether
   * the slice held it back.
   */
  async #refuse(
    slice: Slice,
    kept: Kept,
    header: Header,
    attempt: string,
    code: string,
    message: string,
  ): Promise<boolean> {
    await slice.begin();
    const need = Meter.plus(Slice.again(Store.size(header)), {
      documentsWritten: 1,
      bytesWritten: Store.size({ ...header, tried: attempt, refused: code, message }),
    });
    if (!(await slice.admits(need))) return false;
    await slice.run("refuse", need, async () => {
      await kept.refuse(header, attempt, code, message);
    });
    return true;
  }

  /**
   * The next slice, scheduled while this one has moved the reset on: one that has moved nothing
   * ends failed, so the reset reads `stalled`.
   */
  async #defer(slice: Slice): Promise<void> {
    if (slice.moved) return await this.#next();
    throw new EmbeddedInvariantError("reset: a fresh slice holds back no step it has to take");
  }

  async #next(handed?: Handed): Promise<void> {
    await Reset.start(this.ctx, this.handles, undefined, handed);
  }

  /** What deleting `doc`, as it was read, writes: none for none. */
  static #gone(this: void, doc: object | null): Partial<Usage> {
    if (doc === null) return {};
    const bytes = Store.size({ ...doc });
    return Meter.plus(Slice.again(bytes), { documentsWritten: 1, bytesWritten: bytes });
  }

  /**
   * The value to keep as `head` goes ({@link KeptLaw}) and whether a value is kept for its field
   * already, or none for a field whose kept value a restore under way is placing, which is placed
   * again from its start.
   */
  async #keepable(
    kept: Kept,
    head: Doc<"heads">,
    header: Header | null,
  ): Promise<{ readonly value: Value; readonly held: boolean } | undefined> {
    if (head.table === undefined) return undefined;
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
    slice: Slice,
    search: Search,
    doc: Doc<Cleared>,
  ): Promise<boolean> {
    if (!("search" in doc) || doc.search === undefined || !("field" in doc)) return true;
    const searched = doc.search;
    for (;;) {
      await slice.begin();
      const count = await slice.count(Search.MARK, Search.CLEAR);
      if (count === 0) return false;
      const need = Meter.plus(Search.CLEAR, Slice.times(Search.MARK, count));
      const done = await slice.seek(
        "versions",
        need,
        async () => await search.clear(doc.field, searched, count),
      );
      if (done) return true;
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
