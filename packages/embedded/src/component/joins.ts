import {
  convexToJson,
  type Infer,
  type JSONValue,
  jsonToConvex,
  v,
  type Value,
} from "convex/values";

import { EmbeddedInvariantError } from "../lib/error";
import { LIMITS } from "../lib/limits";
import { DocumentSize } from "../lib/size";
import type { Meter } from "./meter";
import type { Doc, Id, MutationCtx, QueryCtx } from "./server";
import type { Join } from "../../../../docs/spec/mutations/nested.yaml";
import type { Whole } from "../../../../docs/spec/runtime/limits/transactions.yaml";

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

export const joinValueValidator = v.object({
  table: v.string(),
  rowId: v.string(),
  field: v.string(),
  order: v.number(),
  value: v.any(),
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
});
export type JoinHead = Infer<typeof joinHeadValidator>;

/** A head, and its value when the run that asked does not hold it as the join does. */
export const joinHeldValidator = v.object({
  ...joinHeadValidator.fields,
  value: v.optional(v.any()),
});

/** A row whose heads a run asks for, and the stamp of each of its values the run holds, if flushed. */
export const joinHoldingValidator = v.object({
  table: v.string(),
  rowId: v.string(),
  held: v.array(v.object({ field: v.string(), stamp: v.optional(v.number()) })),
});
export type JoinHolding = Infer<typeof joinHoldingValidator>;

/** A scheduled function's id, an upload URL, or a revision named for a checkpoint, by ordinal. */
export const joinEffectValidator = v.object({
  kind: v.union(v.literal("schedule"), v.literal("upload"), v.literal("named")),
  ordinal: v.number(),
  id: v.string(),
  checkpoint: v.optional(v.number()),
});

export const joinFlushValidator = v.object({
  rows: v.array(joinRowValidator),
  values: v.array(joinValueValidator),
  stamp: v.number(),
  effects: v.array(joinEffectValidator),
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

/** {@link Join} */
export class Joins {
  /** What a read may have taken before the next value, which holds up to a document's bytes, still fits. */
  static readonly #ROOM =
    Math.min(LIMITS.bytesRead, LIMITS.functionResultBytes) - LIMITS.documentBytes;

  constructor(private readonly db: Writer) {}

  /** {@link Join}: `rows`' heads, with each value the run does not hold that fits ({@link Whole}). */
  static async heads(
    this: void,
    db: Reader,
    join: Id<"joins">,
    rows: readonly JoinHolding[],
  ): Promise<Array<JoinHead & { value?: unknown }>> {
    await Joins.live(db, join);
    const out: Array<JoinHead & { value?: unknown }> = [];
    const wanted: Array<JoinHead & { value?: unknown }> = [];
    for (const { table, rowId, held } of rows) {
      const stamps = new Map(held.map(({ field, stamp }) => [field, stamp]));
      for (const head of await db
        .query("joinValues")
        .withIndex("by_join_and_field", (q) =>
          q.eq("join", join).eq("table", table).eq("rowId", rowId),
        )
        .collect()) {
        const named: JoinHead & { value?: unknown } = Joins.#head(head);
        out.push(named);
        const stamp = stamps.get(head.field);
        if (!stamps.has(head.field) || (stamp !== undefined && stamp !== head.stamp))
          wanted.push(named);
      }
    }
    let bytes = DocumentSize.value(out);
    for (const head of wanted) {
      if (bytes > Joins.#ROOM) break;
      const value = await Joins.#read(db, join, head.id);
      bytes += DocumentSize.value({ value });
      head.value = value;
    }
    return out;
  }

  /** The values `ids` head, in their order: the prefix a function's result holds ({@link Whole}). */
  static async values(
    this: void,
    db: Reader,
    join: Id<"joins">,
    ids: readonly Id<"joinValues">[],
  ): Promise<unknown[]> {
    await Joins.live(db, join);
    const out = [];
    let bytes = DocumentSize.value([]);
    for (const id of ids) {
      if (out.length > 0 && bytes > Joins.#ROOM) break;
      const value = await Joins.#read(db, join, id);
      bytes += DocumentSize.value(value);
      out.push(value);
    }
    return out;
  }

  /** The value whose JSON the join holds in parts under `value`. */
  static async #read(
    this: void,
    db: Reader,
    join: Id<"joins">,
    value: Id<"joinValues">,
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
    await Joins.live(db, join);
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
  static async live(this: void, db: Reader, join: Id<"joins">): Promise<void> {
    if ((await db.get(join)) === null)
      throw new EmbeddedInvariantError("A join read or written outside the run that holds it.");
  }

  static #head(this: void, head: Doc<"joinValues">): JoinHead {
    const { _id, table, rowId, field, order, stamp } = head;
    return { id: _id, table, rowId, field, order, stamp };
  }

  /** {@link Join}: a join made by its run's first flush. */
  async open(): Promise<Id<"joins">> {
    return await this.db.insert("joins", {});
  }

  /**
   * Takes up what a run wrote since it last wrote here: a row keeps the first order and insert
   * it was written with and is plain once any write was, and a value replaces the one before.
   */
  async flush(join: Id<"joins">, flush: Infer<typeof joinFlushValidator>): Promise<void> {
    const { db } = this;
    await Joins.live(db, join);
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
    for (const { table, rowId, field, order, value } of flush.values) {
      const head = await db
        .query("joinValues")
        .withIndex("by_join_and_field", (q) =>
          q.eq("join", join).eq("table", table).eq("rowId", rowId).eq("field", field),
        )
        .unique();
      const id = await db.insert("joinValues", {
        join,
        table,
        rowId,
        field,
        order: head === null ? order : Math.min(order, head.order),
        stamp,
      });
      if (head !== null) await db.delete(head._id);
      await this.#write(join, id, value);
    }
    for (const effect of flush.effects) await db.insert("joinEffects", { join, ...effect });
  }

  async #write(join: Id<"joins">, value: Id<"joinValues">, held: Value): Promise<void> {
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
      () => db.query("joinRows").withIndex("by_join_and_row", (q) => q.eq("join", join)),
      () => db.query("joinEffects").withIndex("by_join_and_kind", (q) => q.eq("join", join)),
      () => db.query("joinViews").withIndex("by_join_and_row", (q) => q.eq("join", join)),
      () => db.query("joinCheckpoints").withIndex("by_join_and_key", (q) => q.eq("join", join)),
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
