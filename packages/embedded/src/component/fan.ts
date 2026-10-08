import { v, type Infer } from "convex/values";

import { sha256Digest } from "../lib/sha";
import { IndexKey } from "../server/key";
import { Holders } from "./holders";
import type { Doc, MutationCtx } from "./server";

/** Rows one fan job takes; a write of more schedules one job per this many. */
export const FAN_ROWS = 1_024;
/**
 * Index ranges and gets one fan job makes before it hands the rest to the next, under Convex's
 * 4,096; a replica whose one page the row reaches costs four.
 */
export const FAN_RANGES = 3_000;
/** Row holders one range reads at a time. */
const ROW_HOLDERS = 64;
/** Holders one `rows.touch` slice dirties: each reads and deletes it and reads its page. */
export const TOUCH_HOLDERS = 1_000;

/**
 * A row a replicated mutation wrote, as the fan finds what held it: its id, and each field its
 * table's indexes read, encoded as one `IndexKey` element. A deleted row has no keys.
 */
export const changedRowValidator = v.object({
  table: v.string(),
  id: v.string(),
  keys: v.array(v.object({ field: v.string(), key: v.bytes() })),
});

/**
 * Where a fan job resumes: the row, the stage within it (`-1` its id's holders, else the index
 * of the table's shape), and the last replica that shape's topic was scanned past. Shapes are
 * only ever inserted, so an index resumed after one lands revisits a shape and never skips one.
 */
export const fanCursorValidator = v.object({
  row: v.number(),
  shape: v.number(),
  replica: v.union(v.string(), v.null()),
});

export type ChangedRow = Infer<typeof changedRowValidator>;
type FanCursor = Infer<typeof fanCursorValidator>;
type Holder = Doc<"holders">;

const INDEX = "by_topic_and_replicaid_and_lo_and_hi";
const EMPTY = new ArrayBuffer(0);

/**
 * Finds the holders a write reaches and dirties their pages. A holder found is deleted, so a page
 * whose replica never re-runs it costs each of its topics one hit. It writes only `holders` and
 * `pages`, which no replicated mutation reads, so it fans nothing further.
 */
export class Fan {
  #ranges = 0;
  readonly #shapes = new Map<string, Doc<"shapes">[]>();

  constructor(private readonly ctx: MutationCtx) {}

  /** Runs from `at` until every row is fanned, or answers where the next job resumes. */
  async run(rows: readonly ChangedRow[], at: FanCursor | undefined): Promise<FanCursor | null> {
    let { row, shape, replica } = at ?? { row: 0, shape: -1, replica: null };
    for (; row < rows.length; row += 1, shape = -1, replica = null) {
      const changed = rows[row];
      if (changed === undefined) break;
      if (shape === -1) {
        if (!(await this.#held(changed))) return { row, shape, replica };
        shape = 0;
      }
      if (changed.keys.length === 0) continue;
      const shapes = await this.#tableShapes(changed.table);
      for (; shape < shapes.length; shape += 1, replica = null) {
        const described = shapes[shape];
        const target = described === undefined ? undefined : Fan.#target(changed, described);
        if (target === undefined) continue;
        for (;;) {
          if (this.#spent) return { row, shape, replica };
          const next = await this.ctx.db
            .query("holders")
            .withIndex(INDEX, (q) =>
              replica === null
                ? q.eq("topic", target.topic)
                : q.eq("topic", target.topic).gt("replicaId", replica),
            )
            .first();
          this.#ranges += 1;
          if (next === null) break;
          if (!(await this.#containing(target.topic, next.replicaId, target.key))) {
            return { row, shape, replica };
          }
          replica = next.replicaId;
        }
      }
    }
    return null;
  }

  /**
   * Dirties the pages up to `TOUCH_HOLDERS` of the table's holders reach, as a write to each of
   * their topics would; whether any remain. Found holders are deleted, so the next slice starts
   * where this one stopped with no cursor.
   */
  async touch(table: string): Promise<boolean> {
    const held = await this.ctx.db
      .query("holders")
      .withIndex("by_table", (q) => q.eq("table", table))
      .take(TOUCH_HOLDERS);
    for (const holder of held) await this.#hit(holder);
    return held.length === TOUCH_HOLDERS;
  }

  get #spent(): boolean {
    return this.#ranges >= FAN_RANGES;
  }

  /** Every holder of the row's own topic; false when the budget ran out first. */
  async #held(changed: ChangedRow): Promise<boolean> {
    const topic = IndexKey.topic([changed.table, null, changed.id]).slice().buffer;
    for (;;) {
      if (this.#spent) return false;
      const held = await this.ctx.db
        .query("holders")
        .withIndex(INDEX, (q) => q.eq("topic", topic))
        .take(ROW_HOLDERS);
      this.#ranges += 1;
      for (const holder of held) await this.#hit(holder);
      if (held.length < ROW_HOLDERS) return true;
    }
  }

  /**
   * Each of one replica's holders on `topic` whose own range contains `key`: the members of the
   * cluster starting nearest below it, and those reading from the topic's beginning. A replica's
   * clusters on one topic are disjoint, so the nearest is the only one that can hold the key.
   * False when the budget ran out first.
   */
  async #containing(topic: ArrayBuffer, replicaId: string, key: ArrayBuffer): Promise<boolean> {
    const reached = (holder: Holder): boolean =>
      IndexKey.compare(new Uint8Array(key), new Uint8Array(holder.hi)) <= 0;
    if (this.#spent) return false;
    const nearest = await this.ctx.db
      .query("holders")
      .withIndex(INDEX, (q) => q.eq("topic", topic).eq("replicaId", replicaId).lt("lo", key))
      .order("desc")
      .first();
    this.#ranges += 1;
    if (nearest === null) return true;
    if (nearest.lo.byteLength > 0 && reached(nearest)) {
      const members = await this.ctx.db
        .query("holders")
        .withIndex(INDEX, (q) =>
          q.eq("topic", topic).eq("replicaId", replicaId).eq("lo", nearest.lo).eq("hi", nearest.hi),
        )
        .collect();
      this.#ranges += 1;
      for (const member of members) if (Holders.holds(member.own, key)) await this.#hit(member);
    }
    // The nearest below the key reads from the topic's beginning only when no range starts
    // below it, and is then the widest such read: the first to look at.
    const whole = async () => {
      this.#ranges += 1;
      return await this.ctx.db
        .query("holders")
        .withIndex(INDEX, (q) => q.eq("topic", topic).eq("replicaId", replicaId).eq("lo", EMPTY))
        .order("desc")
        .first();
    };
    for (let next = nearest.lo.byteLength === 0 ? nearest : await whole(); ; next = await whole()) {
      if (next === null || !reached(next)) return true;
      await this.#hit(next);
      if (this.#spent) return false;
    }
  }

  async #hit(holder: Holder): Promise<void> {
    await this.ctx.db.delete("holders", holder._id);
    const page = await this.ctx.db.get("pages", holder.pageId);
    this.#ranges += 1;
    if (page !== null && !page.dirty) await this.ctx.db.patch("pages", page._id, { dirty: true });
  }

  async #tableShapes(table: string): Promise<Doc<"shapes">[]> {
    const known = this.#shapes.get(table);
    if (known !== undefined) return known;
    const shapes = await this.ctx.db
      .query("shapes")
      .withIndex("by_table_and_index_and_length", (q) => q.eq("table", table))
      .collect();
    this.#ranges += 1;
    this.#shapes.set(table, shapes);
    return shapes;
  }

  /** The topic a row falls in under `shape`, and its key there. */
  static #target(
    changed: ChangedRow,
    shape: Doc<"shapes">,
  ): { topic: ArrayBuffer; key: ArrayBuffer } | undefined {
    const parts: Uint8Array[] = [];
    for (const field of shape.fields) {
      const key = changed.keys.find((entry) => entry.field === field)?.key;
      if (key === undefined) return undefined;
      parts.push(new Uint8Array(key));
    }
    const topic = sha256Digest(
      IndexKey.join([IndexKey.encode([shape.table, shape.index]), ...parts.slice(0, shape.length)]),
    );
    return {
      topic: topic.slice().buffer,
      key: IndexKey.join(parts.slice(shape.length)).slice().buffer,
    };
  }
}
