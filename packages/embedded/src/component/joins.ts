import {
  convexToJson,
  type Infer,
  type JSONValue,
  jsonToConvex,
  v,
  type Value,
} from "convex/values";

import { revisionValidator } from "../contract/revision";
import { EmbeddedInvariantError } from "../lib/error";
import { LIMITS } from "../lib/limits";
import { DocumentSize } from "../lib/size";
import type { Meter } from "./meter";
import { readValidator } from "./sequenced/answers";
import { carriedValidator } from "./uploads";
import type { Doc, Id, MutationCtx, QueryCtx } from "./server";
import type { Join } from "../../../../docs/spec/mutations/nested.yaml";
import type { Whole } from "../../../../docs/spec/runtime/limits/transactions.yaml";

/** One revision checkpoint a device's run made, in run order ({@link Join}). */
export const checkpointValidator = v.union(
  v.object({
    ordinal: v.number(),
    operation: v.union(v.literal("create"), v.literal("retain")),
    table: v.string(),
    rowId: v.string(),
  }),
  // A restore of a refused write carries the revision its device restored: the deployment
  // never holds a write it denied.
  v.object({
    ordinal: v.number(),
    operation: v.literal("restore"),
    table: v.string(),
    rowId: v.string(),
    revision: revisionValidator,
  }),
);
export type Checkpoint = Infer<typeof checkpointValidator>;

/**
 * How far a joined run has gone: the order its rows and values were first written in, and how many
 * rows it inserted, functions it scheduled, upload URLs it made, files it stored, revisions it
 * named, checkpoints it took and times it handed its join values.
 */
export const countersValidator = v.object({
  order: v.number(),
  inserts: v.number(),
  schedules: v.number(),
  uploads: v.number(),
  files: v.number(),
  named: v.number(),
  checkpoint: v.number(),
  flushes: v.number(),
});
export type Counters = Infer<typeof countersValidator>;

/** What a replay's nested calls read of it: its writer, record, clock and the files it stored. */
export const joinReplayValidator = v.object({
  writer: v.bytes(),
  since: v.number(),
  counter: v.number(),
  mutationTime: v.number(),
  randomSeed: v.string(),
  files: v.array(v.union(carriedValidator, v.null())),
});

/** A row the run wrote: whether it inserted it (and its insert's ordinal), and wrote it plainly. */
export const joinRowValidator = v.object({
  table: v.string(),
  rowId: v.string(),
  inserted: v.boolean(),
  plain: v.boolean(),
  order: v.number(),
  insert: v.optional(v.number()),
});
export type JoinRow = Infer<typeof joinRowValidator>;

/**
 * The value the run wrote last to one collaborative field of a row: whole, or, when `edit`, as
 * the edit of the field's `B` that makes it (`server/delta.ts`), which every run of the join reads
 * alike.
 */
export const joinValueValidator = v.object({
  table: v.string(),
  rowId: v.string(),
  field: v.string(),
  order: v.number(),
  value: v.any(),
  edit: v.optional(v.literal(true)),
});
export type JoinValue = Omit<Infer<typeof joinValueValidator>, "value"> & { value: unknown };

/**
 * Where a join holds one field's value: the flush that wrote it last (its `stamp`, which no other
 * flush of the join shares, a rolled-back one leaving none behind), so a run reads again only the
 * values it does not hold as that flush wrote them.
 */
export const joinHeadValidator = v.object({
  id: v.id("joinValues"),
  table: v.string(),
  rowId: v.string(),
  field: v.string(),
  order: v.number(),
  stamp: v.number(),
  edit: v.optional(v.literal(true)),
});
export type JoinHead = Infer<typeof joinHeadValidator>;

/** A scheduled function's id, an upload URL, or a revision named for a checkpoint, by ordinal. */
export const joinEffectValidator = v.object({
  kind: v.union(v.literal("schedule"), v.literal("upload"), v.literal("named")),
  ordinal: v.number(),
  id: v.string(),
  checkpoint: v.optional(v.number()),
});

/** The `B` a join holds of rows, each field's `base` a `Based` as the run that handed it read it. */
export const joinBasesValidator = v.array(
  v.object({
    table: v.string(),
    rowId: v.string(),
    lineage: v.string(),
    fields: v.array(v.object({ field: v.string(), ref: v.string(), base: v.any() })),
  }),
);

/**
 * What a run hands its join before a nested call, or a nested call as it returns: what it wrote,
 * and each `B` it read that the join does not hold.
 */
export const joinFlushValidator = v.object({
  rows: v.array(joinRowValidator),
  values: v.array(joinValueValidator),
  bases: readValidator,
  stamp: v.number(),
  effects: v.array(joinEffectValidator),
  counters: countersValidator,
});

/** A join's ledger as its run takes it back: its values by their heads. */
export const joinDrainValidator = v.object({
  rows: v.array(joinRowValidator),
  heads: v.array(joinHeadValidator),
  effects: v.array(joinEffectValidator),
});

/**
 * A field's value as its join keeps it: its Convex JSON in parts of at most half a document's
 * bytes, since a value `fits` holds to a document's bytes as JSON, and a document holding it beside
 * its keys may pass them.
 */
const PART = LIMITS.documentBytes / 2;

type Reader = QueryCtx["db"];
type Writer = MutationCtx["db"];

/**
 * A replicated mutation run's join ({@link Join}): what its nested calls
 * share, in rows only its transaction holds. The run writes its replay's bases and checkpoints
 * once, at its first nested call; it and each nested call write what they wrote and the `B` they
 * read since they last wrote here before a nested call starts and as one returns, so a call
 * carries and answers only the join's id and counters, and reads only the rows it reads. A nested
 * call that throws rolls back what it wrote here with the rest of its writes. The run takes the
 * whole ledger back once, as its handler returns, and ends the join before its transaction
 * commits; a pass deletes the rest after it.
 */
export class Joins {
  constructor(private readonly db: Writer) {}

  /** The join `id`, while the calling transaction holds it. */
  static async held(this: void, db: Reader, id: string) {
    const join = db.normalizeId("joins", id);
    return join === null ? null : await db.get(join);
  }

  /**
   * What the replay carried of each of `refs`, by `fieldRef`: the seq its device's run read it at,
   * and whether its record writes it.
   */
  static async fields(
    this: void,
    db: Reader,
    join: Id<"joins">,
    refs: readonly string[],
  ): Promise<{ bases: Map<string, number>; writes: Set<string> }> {
    const bases = new Map<string, number>();
    const writes = new Set<string>();
    for (const ref of refs) {
      const row = await db
        .query("joinFields")
        .withIndex("by_join_and_ref", (q) => q.eq("join", join).eq("ref", ref))
        .unique();
      if (row?.seq !== undefined) bases.set(ref, row.seq);
      if (row?.written === true) writes.add(ref);
    }
    return { bases, writes };
  }

  static async checkpoint(
    this: void,
    db: Reader,
    join: Id<"joins">,
    ordinal: number,
  ): Promise<Checkpoint | null> {
    await Joins.#live(db, join);
    const row = await db
      .query("joinCheckpoints")
      .withIndex("by_join_and_ordinal", (q) => q.eq("join", join).eq("ordinal", ordinal))
      .unique();
    return row?.checkpoint ?? null;
  }

  /** Where the join holds the values written to `rows`' collaborative fields. */
  static async heads(
    this: void,
    db: Reader,
    join: Id<"joins">,
    rows: readonly { table: string; rowId: string }[],
  ): Promise<JoinHead[]> {
    await Joins.#live(db, join);
    const out: JoinHead[] = [];
    for (const { table, rowId } of rows)
      for (const head of await db
        .query("joinValues")
        .withIndex("by_join_and_field", (q) =>
          q.eq("join", join).eq("table", table).eq("rowId", rowId),
        )
        .collect())
        out.push(Joins.#head(head));
    return out;
  }

  /** The values `ids` head, in their order: the prefix a function's result holds ({@link Whole}). */
  static async values(
    this: void,
    db: Reader,
    join: Id<"joins">,
    ids: readonly Id<"joinValues">[],
  ): Promise<unknown[]> {
    await Joins.#live(db, join);
    const out = [];
    let bytes = DocumentSize.value([]);
    for (const id of ids) {
      const value = await Joins.#read(db, join, id);
      bytes += DocumentSize.value(value);
      if (out.length > 0 && bytes > LIMITS.functionResultBytes) break;
      out.push(value);
    }
    return out;
  }

  /** The `B` the join holds of `rows`' named fields, as many rows as a result holds ({@link Whole}). */
  static async bases(
    this: void,
    db: Reader,
    join: Id<"joins">,
    rows: readonly { table: string; rowId: string; fields: readonly string[] }[],
  ): Promise<Infer<typeof joinBasesValidator>> {
    await Joins.#live(db, join);
    const out = [];
    let bytes = DocumentSize.value([]);
    for (const { table, rowId, fields } of rows) {
      const wanted = new Set(fields);
      let lineage: string | undefined;
      const found = [];
      for await (const held of db
        .query("joinBases")
        .withIndex("by_join_and_row", (q) =>
          q.eq("join", join).eq("table", table).eq("rowId", rowId),
        )) {
        lineage = held.lineage;
        const parsed = await Joins.#read(db, join, held._id);
        if (!Array.isArray(parsed)) continue;
        for (const entry of parsed) {
          if (!Array.isArray(entry)) continue;
          const [field, ref, base] = entry;
          if (typeof field === "string" && typeof ref === "string" && wanted.has(field))
            found.push({ field, ref, base });
        }
      }
      if (lineage === undefined || found.length === 0) continue;
      const row = { table, rowId, lineage, fields: found };
      bytes += DocumentSize.value(row);
      if (out.length > 0 && bytes > LIMITS.functionResultBytes) break;
      out.push(row);
    }
    return out;
  }

  /** The value whose JSON the join holds in parts under `value`. */
  static async #read(
    this: void,
    db: Reader,
    join: Id<"joins">,
    value: Id<"joinValues"> | Id<"joinBases">,
  ): Promise<Value> {
    let json = "";
    for await (const { json: part } of db
      .query("joinParts")
      .withIndex("by_join_and_value", (q) => q.eq("join", join).eq("value", value)))
      json += part;
    const parsed: JSONValue = JSON.parse(json);
    return jsonToConvex(parsed);
  }

  /** Every row, effect and value head of the join, which its run takes back as it returns. */
  static async drain(
    this: void,
    db: Reader,
    join: Id<"joins">,
  ): Promise<Infer<typeof joinDrainValidator>> {
    await Joins.#live(db, join);
    const rows = (
      await db
        .query("joinRows")
        .withIndex("by_join_and_row", (q) => q.eq("join", join))
        .collect()
    ).map(({ _id, _creationTime, join: _row, ...row }) => row);
    const effects = (
      await db
        .query("joinEffects")
        .withIndex("by_join_and_kind", (q) => q.eq("join", join))
        .collect()
    ).map(({ _id, _creationTime, join: _effect, ...effect }) => effect);
    const heads = (
      await db
        .query("joinValues")
        .withIndex("by_join_and_field", (q) => q.eq("join", join))
        .collect()
    ).map(Joins.#head);
    return { rows, effects, heads };
  }

  /**
   * Refuses a join no transaction holds: its rows stand from its run's commit until the `sweep`
   * pass deletes them, and they hold values only that run's reads disclosed.
   */
  static async #live(this: void, db: Reader, join: Id<"joins">): Promise<void> {
    if ((await db.get(join)) === null)
      throw new EmbeddedInvariantError("A join read or written outside the run that holds it.");
  }

  static #head(this: void, head: Doc<"joinValues">): JoinHead {
    const { _id, table, rowId, field, order, stamp, edit } = head;
    return { id: _id, table, rowId, field, order, stamp, ...(edit ? { edit } : {}) };
  }

  /** Opens a join, with its replay's bases and checkpoints when it joins a device's record. */
  async open(
    counters: Counters,
    replay?: Infer<typeof joinReplayValidator> & {
      bases: readonly { ref: string; base: number }[];
      writes: readonly string[];
      checkpoints: readonly Checkpoint[];
    },
  ): Promise<Id<"joins">> {
    if (replay === undefined) return await this.db.insert("joins", { counters });
    const { bases, writes, checkpoints, ...held } = replay;
    const join = await this.db.insert("joins", { counters, replay: held });
    const written = new Set(writes);
    for (const { ref, base } of bases)
      await this.db.insert("joinFields", { join, ref, seq: base, written: written.has(ref) });
    const based = new Set(bases.map(({ ref }) => ref));
    for (const ref of written)
      if (!based.has(ref)) await this.db.insert("joinFields", { join, ref, written: true });
    for (const checkpoint of checkpoints)
      await this.db.insert("joinCheckpoints", { join, ordinal: checkpoint.ordinal, checkpoint });
    return join;
  }

  /**
   * Takes up what a run wrote since it last wrote here: a row keeps the first order and insert
   * it was written with and is plain once any write was, and a value replaces the one before.
   */
  async flush(join: Id<"joins">, flush: Infer<typeof joinFlushValidator>): Promise<void> {
    const { db } = this;
    await Joins.#live(db, join);
    for (const row of flush.rows) {
      const held = await db
        .query("joinRows")
        .withIndex("by_join_and_row", (q) =>
          q.eq("join", join).eq("table", row.table).eq("rowId", row.rowId),
        )
        .unique();
      if (held === null) await db.insert("joinRows", { join, ...row });
      else
        await db.patch(held._id, {
          inserted: held.inserted || row.inserted,
          plain: held.plain || row.plain,
          order: Math.min(held.order, row.order),
          ...(held.insert === undefined && row.insert !== undefined ? { insert: row.insert } : {}),
        });
    }
    const { stamp } = flush;
    for (const { table, rowId, field, order, value, edit } of flush.values) {
      const head = await db
        .query("joinValues")
        .withIndex("by_join_and_field", (q) =>
          q.eq("join", join).eq("table", table).eq("rowId", rowId).eq("field", field),
        )
        .unique();
      let id: Id<"joinValues">;
      if (head === null)
        id = await db.insert("joinValues", {
          join,
          table,
          rowId,
          field,
          order,
          stamp,
          ...(edit ? { edit } : {}),
        });
      else {
        id = head._id;
        for await (const part of db
          .query("joinParts")
          .withIndex("by_join_and_value", (q) => q.eq("join", join).eq("value", id)))
          await db.delete(part._id);
        await db.patch(id, {
          order: Math.min(order, head.order),
          stamp,
          edit,
        });
      }
      await this.#write(join, id, value);
    }
    for (const { table, rowId, lineage, fields } of flush.bases)
      await this.#write(
        join,
        await db.insert("joinBases", { join, table, rowId, lineage }),
        fields.map(({ field, ref, base }) => [field, ref, base]),
      );
    for (const effect of flush.effects) await db.insert("joinEffects", { join, ...effect });
    await db.patch(join, { counters: flush.counters });
  }

  async #write(
    join: Id<"joins">,
    value: Id<"joinValues"> | Id<"joinBases">,
    held: Value,
  ): Promise<void> {
    const json = new TextEncoder().encode(JSON.stringify(convexToJson(held)));
    // A part may end inside a code point, which the stream carries into the next part.
    const decoder = new TextDecoder();
    for (let at = 0, part = 0; at < json.length; at += PART, part++)
      await this.db.insert("joinParts", {
        join,
        value,
        part,
        json: decoder.decode(json.subarray(at, at + PART), { stream: true }),
      });
  }

  /**
   * Ends the join: no nested call joins it again, and the pass `sweep` steps deletes what it held
   * after the run's transaction commits, so the run never reads back what it handed the join.
   */
  async leave(join: Id<"joins">): Promise<void> {
    await this.db.delete(join);
  }

  /** Deletes what the ended `join` held while `meter` has room; whether any is left. */
  async sweep(join: Id<"joins">, meter: Meter): Promise<boolean> {
    const { db } = this;
    // A query is spent once taken, so each page is a query of its own, after the deletes before it.
    const tables = [
      () => db.query("joinParts").withIndex("by_join_and_value", (q) => q.eq("join", join)),
      () => db.query("joinValues").withIndex("by_join_and_field", (q) => q.eq("join", join)),
      () => db.query("joinBases").withIndex("by_join_and_row", (q) => q.eq("join", join)),
      () => db.query("joinRows").withIndex("by_join_and_row", (q) => q.eq("join", join)),
      () => db.query("joinEffects").withIndex("by_join_and_kind", (q) => q.eq("join", join)),
      () => db.query("joinCheckpoints").withIndex("by_join_and_ordinal", (q) => q.eq("join", join)),
      () => db.query("joinFields").withIndex("by_join_and_ref", (q) => q.eq("join", join)),
    ];
    for (const query of tables)
      for (;;) {
        const room = await meter.room(Number.POSITIVE_INFINITY);
        if (room === 0) return true;
        const held = await query().take(room);
        for (const { _id } of held) await db.delete(_id);
        if (held.length < room) break;
      }
    return false;
  }
}
