import { type Infer, v } from "convex/values";

import { CURRENT_WIRE_CONTRACT_ID } from "../contract/wire";
import {
  EmbeddedInadmissibleError,
  EmbeddedInvalidArgumentError,
  EmbeddedInvariantError,
} from "../lib/error";
import { Limit, type Usage } from "../lib/limit";
import { LIMITS } from "../lib/limits";
import { DocumentSize } from "../lib/size";
import { type Header, Kept, type Rendering } from "./kept";
import { Meter } from "./meter";
import { Plan, type Planned } from "./plan";
import type { declaredValidator } from "./schema";
import { Bytes } from "./sequenced/bytes";
import type { Head } from "./sequenced/fields";
import { Hosted } from "./sequenced/hosted";
import { Manifests } from "./sequenced/manifests";
import type { Handles } from "./sequenced/handles";
import { Search } from "./sequenced/search";
import { Store } from "./sequenced/store";
import type { Doc, Id, MutationCtx, QueryCtx } from "./server";
import { Slice } from "./slice";
import { type Cleared, CLEARED, Stamp } from "./stamp";
import type { Passed } from "../../../../docs/spec/search/handles.yaml";
import type {
  Cleared as ClearedLaw,
  Cost,
  Declared as DeclaredLaw,
  Kept as KeptLaw,
  Planned as PlannedLaw,
  Restored,
  Searched,
  Slices,
  Undeclared,
  Unplaced,
} from "../../../../docs/spec/sync/reset.md";

/**
 * The collaborative fields a release's schema declares ({@link DeclaredLaw}), as the latest
 * `reset` call wrote them on the stamp.
 */
export type Declared = Infer<typeof declaredValidator>;

/** {@link PlannedLaw} */
export const handedValidator = v.object({
  ref: v.string(),
  rows: v.optional(v.array(v.id("kept"))),
  writes: v.array(
    v.object({
      changes: v.bytes(),
      clock: v.number(),
      minted: v.number(),
      entries: v.number(),
      rendered: v.number(),
      edits: v.number(),
      levels: v.number(),
      height: v.number(),
    }),
  ),
});
export type Handed = Infer<typeof handedValidator>;

interface Planning {
  readonly held: boolean;
  readonly writes: readonly Planned[];
  readonly rows: Id<"kept">[] | undefined;
}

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

  /**
   * One slice, the `slice` the stamp `stamp` counted, which does nothing unless the stamp names it
   * ({@link Slices}); the last stamps the state current. Each table is walked by one query,
   * deleting as it reads: a query begun again after deletes in the same transaction would scan
   * again every row they removed. {@link Cost}
   */
  async step(stamp: Id<"contracts">, slice: number, handed?: Handed): Promise<void> {
    const ctx = this.ctx;
    const row = await ctx.db.query("contracts").first();
    if (row?._id !== stamp || !row.resetting) return;
    const progress = await Stamp.progress(ctx.db, stamp);
    if (progress?.slice !== slice) return;
    const metered = new Slice(new Meter(ctx), Store.size(row));
    try {
      await this.#slice(row, metered, handed);
    } finally {
      metered.report();
    }
  }

  async #slice(row: Doc<"contracts">, slice: Slice, handed: Handed | undefined): Promise<void> {
    const ctx = this.ctx;
    const kept = new Kept(ctx);
    if (row.restoring !== CURRENT_WIRE_CONTRACT_ID) {
      const search = new Search(ctx, this.handles);
      const cleared = await this.#clear(row, slice, kept, search);
      await slice.settle();
      if (!cleared) return;
    }
    await this.#restore(row, slice, kept, handed);
  }

  /** {@link ClearedLaw}: whether it ended, or scheduled the next slice. */
  async #clear(row: Doc<"contracts">, slice: Slice, kept: Kept, search: Search): Promise<boolean> {
    const ctx = this.ctx;
    for await (const marker of ctx.db.query("detached")) {
      const header = await kept.header(marker.field);
      const head = await ctx.db
        .query("heads")
        .withIndex("by_field", (q) => q.eq("field", marker.field))
        .unique();
      if (head !== null && !(await Reset.#searched(slice, search, head))) {
        await this.#defer(slice);
        return false;
      }
      await slice.begin();
      const need = Meter.plus(
        Kept.dropping(header),
        Meter.plus(Reset.#gone(head), Reset.#gone(marker)),
      );
      if (!(await slice.admits(need))) {
        await this.#defer(slice);
        return false;
      }
      await slice.run("detached", need, async () => {
        if (header !== null) await kept.drop(marker.field);
        if (head !== null) await ctx.db.delete("heads", head._id);
        await ctx.db.delete("detached", marker._id);
      });
    }
    for await (const head of ctx.db.query("heads")) {
      const header = head.table === undefined ? null : await kept.header(head.field);
      if (!(await Reset.#searched(slice, search, head))) {
        await this.#defer(slice);
        return false;
      }
      await slice.begin();
      const need = Kept.keeping(head, header);
      const admitted =
        need !== undefined && (await slice.admits(need, Kept.work({ step: "keep", head })));
      if (slice.moved && !admitted) {
        await this.#next();
        return false;
      }
      await slice.run("keep", need ?? {}, async () => {
        const keeping = await this.#keepable(kept, head, header);
        if (keeping !== undefined)
          await kept.keep(head, Kept.json(keeping.value), keeping.held, keeping.rows);
        await ctx.db.delete("heads", head._id);
      });
    }
    for (const table of CLEARED.slice(2)) {
      const rows = Reset.#query(ctx.db, table)[Symbol.asyncIterator]();
      for (let next = await rows.next(); !next.done;) {
        const doc = next.value;
        if (!(await Reset.#searched(slice, search, doc))) {
          await this.#defer(slice);
          return false;
        }
        await slice.begin();
        const gone = [doc];
        let need = Reset.#gone(doc);
        let read: Partial<Usage> = {};
        for (next = await rows.next(); !next.done; next = await rows.next()) {
          read = Meter.plus(read, Slice.again(Store.size({ ...next.value })));
          const more = Meter.plus(need, Reset.#gone(next.value));
          if (!Reset.#plain(next.value) || !slice.holds(Meter.plus(more, read))) break;
          need = more;
          gone.push(next.value);
        }
        if (gone.length > 1) slice.held(need);
        else if (!(await slice.admits(need))) {
          await this.#defer(slice);
          return false;
        }
        await slice.run(`delete.${table}`, Meter.plus(need, read), async () => {
          for (const row of gone) await ctx.db.delete(table, row._id);
        });
      }
    }
    await slice.begin();
    const restoring = Meter.plus(Slice.again(Store.size(row)), {
      documentsWritten: 1,
      bytesWritten: Store.size({ ...row, restoring: CURRENT_WIRE_CONTRACT_ID }),
    });
    await slice.run(
      "restoring",
      restoring,
      async () => await ctx.db.patch("contracts", row._id, { restoring: CURRENT_WIRE_CONTRACT_ID }),
    );
    return true;
  }

  async #restore(
    row: Doc<"contracts">,
    slice: Slice,
    kept: Kept,
    handed: Handed | undefined,
  ): Promise<void> {
    const ctx = this.ctx;
    const declared = new Map<string, Map<string, Declared[number]>>();
    for (const field of row.declared ?? []) {
      const fields = declared.get(field.table) ?? new Map<string, Declared[number]>();
      fields.set(field.field, field);
      declared.set(field.table, fields);
    }
    const attempt = await Stamp.attempt(ctx.db);
    let holding: boolean | undefined;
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
      const manifest = Manifests.cost(table, rowId, name, header.ref, header.lineage);
      let head: Head | null | undefined = await kept.head(header);
      let planning: Planning | undefined;
      holding ??= await kept.holding();
      if (head === null && !(holding && (await kept.planning(header.ref)))) {
        const planned = await this.#plan(slice, kept, header, attempt, target, handed);
        if (planned === "refused") continue;
        if (planned === undefined) return await this.#defer(slice);
        if (!("held" in planned)) return await this.#next(planned);
        planning = planned;
        holding ||= planned.held;
      }
      const rows = planning?.rows;
      const dropping = Kept.dropping(header, rows);
      const drop = Slice.ROW * (dropping.documentsWritten ?? 0);
      const [unheld] = planning?.held === false ? planning.writes : [];
      if (unheld !== undefined) {
        const shared = await kept.shared();
        await slice.begin();
        const changes = Bytes.buffer(unheld.changes);
        const write = { ...unheld, ref: header.ref, write: 0, changes };
        const need = Kept.placing(header, null, write, search !== undefined, shared, manifest);
        const work = Kept.work({ step: "create", write, searched: search !== undefined });
        if (need === undefined || !(await slice.admits(Meter.plus(need, dropping), work + drop))) {
          if (slice.moved)
            return await this.#next({
              ref: header.ref,
              ...(rows === undefined ? {} : { rows }),
              writes: [{ ...unheld, changes }],
            });
          throw new EmbeddedInvariantError("reset: a fresh slice holds back no write of a value");
        }
        await slice.run(
          "create",
          need,
          async () =>
            await kept.place(header, target.kind, write, this.handles, null, search, shared),
          (runs) => ({ changes: unheld.changes.byteLength, runs }),
        );
        head = undefined;
      }
      const held = planning?.held ?? holding;
      for await (const write of held ? kept.planned(header.ref) : []) {
        if (head === undefined) head = await kept.head(header);
        const doc = head;
        const shared = doc === null ? await kept.shared() : undefined;
        await slice.begin();
        const changes = write.changes.byteLength;
        const need = Kept.placing(header, doc, write, search !== undefined, shared, manifest);
        const work = Kept.work({
          step: doc === null ? "create" : "place",
          write,
          searched: search !== undefined,
        });
        if (need === undefined || !(await slice.admits(need, work))) {
          if (slice.moved) return await this.#next();
          throw new EmbeddedInvariantError("reset: a fresh slice holds back no write of a value");
        }
        await slice.run(
          doc === null ? "create" : "place",
          need,
          async () =>
            await kept.place(header, target.kind, write, this.handles, doc, search, shared),
          (runs) => ({ changes, runs }),
        );
        head = undefined;
      }
      if (head === null) {
        const shared = await kept.shared();
        await slice.begin();
        const starting = Kept.starting(header, shared, manifest);
        if (
          !(await slice.admits(Meter.plus(starting, dropping), Kept.work({ step: "start" }) + drop))
        )
          return await this.#defer(slice);
        await slice.run("start", starting, async () => {
          await kept.start(header, target.kind, search, shared);
        });
      }
      await slice.begin();
      if (!(await slice.admits(dropping))) return await this.#defer(slice);
      await slice.run("drop", dropping, async () => await kept.drop(header.ref, rows));
    }
    await ctx.db.replace("contracts", row._id, {
      wire: CURRENT_WIRE_CONTRACT_ID,
      resetting: false,
    });
    for await (const progress of ctx.db.query("slices"))
      await ctx.db.delete("slices", progress._id);
  }

  /** {@link PlannedLaw}, {@link Unplaced} */
  async #plan(
    slice: Slice,
    kept: Kept,
    header: Header,
    attempt: string,
    target: Declared[number],
    handed: Handed | undefined,
  ): Promise<Planning | "refused" | Handed | undefined> {
    const refusal = DocumentSize.refusal(header.bytes ?? 0);
    if (refusal !== undefined)
      return (await this.#refuse(slice, kept, header, attempt, "EMBEDDED_INADMISSIBLE", refusal))
        ? "refused"
        : undefined;
    const carried = handed?.ref === header.ref ? handed : undefined;
    let planned: Planned[] | "refused" | undefined = carried?.writes.map((write) => ({
      ...write,
      changes: Bytes.of(write.changes),
    }));
    let rows = carried?.rows;
    if (planned === undefined) {
      await slice.begin();
      const need = Meter.plus(
        Kept.reading(header),
        Meter.plus(Slice.WHOLE, Slice.again(Store.size(header))),
      );
      if (!(await slice.admits(need, Kept.work({ step: "plan", header })))) return undefined;
      planned = await slice.run("plan", need, async () => {
        try {
          const writer = new Hosted(header.ref, target.kind).writer;
          const read = await kept.read(header);
          rows = read.rows;
          return Plan.of(read.value, target.kind, writer, header.clock ?? 0);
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
    if (planned.length === 0) return { held: false, writes: planned, rows };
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
    if (writes.length === 1) return { held: false, writes, rows };
    await slice.begin();
    if (!(await slice.admits(held))) {
      if (!slice.moved)
        throw new EmbeddedInvariantError("reset: a fresh slice holds back no plan of a value");
      return {
        ref: header.ref,
        ...(rows === undefined ? {} : { rows }),
        writes: writes.map((write) => ({ ...write, changes: Bytes.buffer(write.changes) })),
      };
    }
    await slice.run("hold", held, async () => await kept.plan(header.ref, writes));
    return { held: true, writes, rows };
  }

  /** {@link Unplaced} */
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

  /** {@link Cost} */
  async #defer(slice: Slice): Promise<void> {
    if (slice.moved) return await this.#next();
    throw new EmbeddedInvariantError("reset: a fresh slice holds back no step it has to take");
  }

  async #next(handed?: Handed): Promise<void> {
    await Stamp.start(this.ctx, this.handles, undefined, handed);
  }

  static #gone(this: void, doc: object | null): Partial<Usage> {
    if (doc === null) return {};
    return Meter.plus(Slice.again(Store.size({ ...doc })), { documentsWritten: 1 });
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
  ): Promise<(Rendering & { readonly held: boolean }) | undefined> {
    if (head.table === undefined) return undefined;
    if (header !== null && header.tried === "") return undefined;
    const rendering = await kept.render(head);
    return rendering === undefined ? undefined : { ...rendering, held: header !== null };
  }

  static #plain(this: void, doc: Doc<Cleared>): boolean {
    return !("search" in doc) || doc.search === undefined || !("field" in doc);
  }

  /**
   * Whether the slice may delete `doc`, its marks gone first when it is a head or a settlement
   * naming a searched copy ({@link Searched}): a mark left once both are gone names a version
   * already deleted.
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
      const room = search.room(searched.table);
      const call = room === undefined ? Search.CALLED : {};
      const range = { databaseQueries: 1 };
      const count = Math.min(
        await slice.count(Search.TAKEN, Meter.plus(range, call)),
        room ?? LIMITS.arrayItems,
        Math.floor((Slice.WORK - Slice.CALL) / (Slice.ROW * (Search.TAKEN.documentsWritten ?? 1))),
      );
      const need = Meter.plus(Meter.plus(range, call), Slice.times(Search.TAKEN, count));
      const work = (room === undefined ? Slice.CALL : 0) + Slice.ROW * (need.documentsWritten ?? 0);
      if (count === 0 || !(await slice.admits(need, work, false))) {
        if (await slice.settle()) continue;
        return false;
      }
      const taken = await slice.seek(
        "versions",
        need,
        async () => await search.take(doc.field, searched, count),
      );
      if (taken > 0)
        slice.owe(
          Meter.plus(call, Slice.times(Search.OWED, taken)),
          async () => await slice.seek("retire", slice.owed, async () => await search.retired()),
        );
      if (taken < count) return true;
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
}
