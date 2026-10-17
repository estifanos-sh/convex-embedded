import { v, type Infer } from "convex/values";

import { Hasher } from "../lib/digest";
import { Domain } from "../lib/domain";
import { IndexKey } from "../server/key";
import { internal } from "./_generated/api";
import { Meter } from "./meter";
import { changedRowValidator } from "./model";
import { Flags } from "./flags";
import { Holders } from "./holders";
import type { Doc, MutationCtx } from "./server";

/** Rows one fan job takes; a write of more schedules one job per this many. */
export const FAN_ROWS = 1_024;
/** Row holders, or cluster members, one range reads at most. */
const ROW_HOLDERS = 64;
/** Holders one `rows.touch` slice reads at most. */
const TOUCH_HOLDERS = 1_000;

const shapeKeyValidator = v.object({ index: v.string(), length: v.number() });

/**
 * Where a fan job resumes: the row, whether its id's holders are done, and the shape being fanned
 * (`null` before the first). A shape is found by its key, so one inserted meanwhile is fanned when
 * it sorts after the cursor and skipped when it sorts before; a page that registered it read after
 * the write. A holder found is deleted, so the shape's topic is stabbed again from the start.
 */
export const fanCursorValidator = v.object({
  row: v.number(),
  held: v.boolean(),
  shape: v.union(shapeKeyValidator, v.null()),
});

export type ChangedRow = Infer<typeof changedRowValidator>;
type FanCursor = Infer<typeof fanCursorValidator>;
type ShapeKey = Infer<typeof shapeKeyValidator>;
type Holder = Doc<"holders">;

const SHAPES = "by_table_and_index_and_length";

/**
 * Finds the holders a write reaches and dirties their pages. A holder found is deleted, so a page
 * whose replica never re-runs it costs each of its topics one hit. It writes only `holders`,
 * `ranges` and `flags`, which no replicated mutation reads, so it fans nothing further. Every
 * read takes what its meter admits, and a job whose meter is spent answers where the
 * next resumes.
 */
export class Fan {
  readonly #meter: Meter;
  readonly #holders: Holders;
  readonly #flags: Flags<MutationCtx>;

  constructor(private readonly ctx: MutationCtx) {
    this.#meter = new Meter(ctx);
    this.#holders = new Holders(ctx, this.#meter);
    this.#flags = new Flags(ctx);
  }

  /**
   * Hands `rows` to the fan, one job per `FAN_ROWS`: those of a table some page holds without
   * watching it. A watched page registers no holders, so a table none holds has nothing to fan;
   * a holder registered after this read conflicts with it and orders after the write.
   */
  async schedule(changed: readonly ChangedRow[]): Promise<void> {
    const held = new Map<string, Promise<boolean>>();
    for (const { table } of changed) {
      if (!held.has(table))
        held.set(
          table,
          this.ctx.db
            .query("holders")
            .withIndex("by_table", (q) => q.eq("table", table))
            .first()
            .then((holder) => holder !== null),
        );
    }
    const holding = new Set<string>();
    for (const [table, found] of held) if (await found) holding.add(table);
    const rows = changed.filter(({ table }) => holding.has(table));
    for (let start = 0; start < rows.length; start += FAN_ROWS) {
      await this.ctx.scheduler.runAfter(0, internal.rows.fan, {
        rows: rows.slice(start, start + FAN_ROWS),
      });
    }
  }

  /** Runs from `at` until every row is fanned, or answers where the next job resumes. */
  async run(rows: readonly ChangedRow[], at: FanCursor | undefined): Promise<FanCursor | null> {
    let { row, held, shape } = at ?? { row: 0, held: false, shape: null };
    for (; row < rows.length; row += 1, held = false, shape = null) {
      const changed = rows[row];
      if (changed === undefined) break;
      if (!held) {
        if (!(await this.#held(changed))) return { row, held, shape };
        held = true;
      }
      if (changed.keys.length === 0) continue;
      const keys = new Map(changed.keys.map(({ field, key }) => [field, key]));
      if (await this.#meter.spent()) return { row, held, shape };
      let described = await (shape === null
        ? this.#shape(changed.table, undefined)
        : this.#exact(changed.table, shape));
      for (; described !== null; described = await this.#shape(changed.table, shape)) {
        shape = { index: described.index, length: described.length };
        const target = Fan.#target(keys, described);
        if (target !== undefined && !(await this.#containing(target.topic, target.key)))
          return { row, held, shape };
        if (await this.#meter.spent()) return { row, held, shape };
      }
    }
    return null;
  }

  /** The table's first shape past `after`, in index order. */
  async #shape(table: string, after: ShapeKey | undefined): Promise<Doc<"shapes"> | null> {
    let next: Doc<"shapes"> | null = null;
    if (after !== undefined) {
      next = await this.ctx.db
        .query("shapes")
        .withIndex(SHAPES, (q) =>
          q.eq("table", table).eq("index", after.index).gt("length", after.length),
        )
        .first();
      if (next !== null) return next;
    }
    next = await this.ctx.db
      .query("shapes")
      .withIndex(SHAPES, (q) =>
        after === undefined ? q.eq("table", table) : q.eq("table", table).gt("index", after.index),
      )
      .first();
    return next;
  }

  /** The table's shape at `key`, which shapes are never deleted from. */
  async #exact(table: string, key: ShapeKey): Promise<Doc<"shapes"> | null> {
    const shape = await this.ctx.db
      .query("shapes")
      .withIndex(SHAPES, (q) =>
        q.eq("table", table).eq("index", key.index).eq("length", key.length),
      )
      .first();
    return shape;
  }

  /**
   * Dirties the pages the table's holders reach, up to `TOUCH_HOLDERS` as its meter admits,
   * as a write to each of their topics would; whether any remain. Found holders are deleted, so
   * the next slice starts where this one stopped with no cursor.
   */
  async touch(table: string): Promise<boolean> {
    const room = await this.#meter.room(TOUCH_HOLDERS);
    if (room === 0) return true;
    const held = await this.ctx.db
      .query("holders")
      .withIndex("by_table", (q) => q.eq("table", table))
      .take(room);
    for (const holder of held) {
      if (await this.#meter.spent()) return true;
      await this.#hit(holder);
    }
    return held.length === room;
  }

  /** Every holder of the row's own topic; false when the budget ran out first. */
  async #held(changed: ChangedRow): Promise<boolean> {
    const topic = IndexKey.topic([changed.table, null, changed.id]).slice().buffer;
    for (;;) {
      const room = await this.#meter.room(ROW_HOLDERS);
      if (room === 0) return false;
      const held = await this.ctx.db
        .query("holders")
        .withIndex("by_topic", (q) => q.eq("topic", topic))
        .take(room);
      for (const holder of held) {
        if (await this.#meter.spent()) return false;
        await this.#hit(holder);
      }
      if (held.length < room) return true;
    }
  }

  /**
   * Dirties every holder on `topic`, of any replica, whose range holds `key`: the holders of each
   * range a stab finds, every one a hit, the range deleted with its last. False when the budget
   * ran out first; the next job stabs again, finding what is left.
   */
  async #containing(topic: ArrayBuffer, key: ArrayBuffer): Promise<boolean> {
    for (const range of await this.#holders.stab(topic, key)) {
      for (;;) {
        const room = await this.#meter.room(ROW_HOLDERS);
        if (room === 0) return false;
        const members = await this.ctx.db
          .query("holders")
          .withIndex("by_range", (q) => q.eq("range", range._id))
          .take(room);
        for (const member of members) {
          if (await this.#meter.spent()) return false;
          await this.ctx.db.delete("holders", member._id);
          await this.#flags.mark(member.pageId, member.generation);
        }
        if (members.length < room) break;
      }
      await this.ctx.db.delete("ranges", range._id);
    }
    return true;
  }

  async #hit(holder: Holder): Promise<void> {
    await this.#holders.remove(holder);
    await this.#flags.mark(holder.pageId, holder.generation);
  }

  /** The topic a row, by its key for each field, falls in under `shape`, and its key there. */
  static #target(
    keys: ReadonlyMap<string, ArrayBuffer>,
    shape: Doc<"shapes">,
  ): { topic: ArrayBuffer; key: ArrayBuffer } | undefined {
    const parts: Uint8Array[] = [];
    for (const field of shape.fields) {
      const key = keys.get(field);
      if (key === undefined) return undefined;
      parts.push(new Uint8Array(key));
    }
    const topic = new Hasher(Domain.INDEX_TOPIC)
      .fixed(
        IndexKey.join([
          IndexKey.encode([shape.table, shape.index]),
          ...parts.slice(0, shape.length),
        ]),
      )
      .finish();
    return {
      topic: topic.slice().buffer,
      key: IndexKey.join(parts.slice(shape.length)).slice().buffer,
    };
  }
}
