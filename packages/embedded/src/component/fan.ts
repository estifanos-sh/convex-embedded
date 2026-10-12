import { v, type Infer } from "convex/values";

import { Hasher } from "../lib/digest";
import { Domain } from "../lib/domain";
import { IndexKey } from "../server/key";
import { internal } from "./_generated/api";
import { Allowance } from "./allowance";
import { changedRowValidator } from "./model";
import { Flags } from "./flags";
import { Holders, type Range } from "./holders";
import type { Doc, Id, MutationCtx } from "./server";

/** Rows one fan job takes; a write of more schedules one job per this many. */
export const FAN_ROWS = 1_024;
/** Row holders, or cluster members, one range reads at most. */
const ROW_HOLDERS = 64;
/** Holders one `rows.touch` slice reads at most. */
const TOUCH_HOLDERS = 1_000;

/**
 * Where a replica's walk of a topic resumes: the cluster whose members it was reading (`null`
 * once it reads the holders from the topic's beginning) and the creation time of the last member
 * read.
 */
const walkValidator = v.object({
  replicaId: v.string(),
  cluster: v.union(v.id("clusters"), v.null()),
  after: v.union(v.number(), v.null()),
});

const shapeKeyValidator = v.object({ index: v.string(), length: v.number() });

/**
 * Where a fan job resumes: the row, whether its id's holders are done, the shape being fanned
 * (`null` before the first), the last replica that shape's topic was scanned past, and the walk
 * of the replica after it when one was cut short. A shape is found by its key, so one inserted
 * meanwhile is fanned when it sorts after the cursor and skipped when it sorts before; a page
 * that registered it read after the write.
 */
export const fanCursorValidator = v.object({
  row: v.number(),
  held: v.boolean(),
  shape: v.union(shapeKeyValidator, v.null()),
  replica: v.union(v.string(), v.null()),
  walk: v.optional(walkValidator),
});

export type ChangedRow = Infer<typeof changedRowValidator>;
type FanCursor = Infer<typeof fanCursorValidator>;
type ShapeKey = Infer<typeof shapeKeyValidator>;
type Walk = Omit<Infer<typeof walkValidator>, "replicaId">;
type Holder = Doc<"holders">;

const INDEX = "by_topic_and_replicaid_and_lo_and_hi";
const CLUSTERS = "by_topic_and_replicaid_and_parent_and_lo";
const SHAPES = "by_table_and_index_and_length";
const EMPTY = new ArrayBuffer(0);

/**
 * Finds the holders a write reaches and dirties their pages. A holder found is deleted, so a page
 * whose replica never re-runs it costs each of its topics one hit. It writes only `holders`,
 * `clusters` and `flags`, which no replicated mutation reads, so it fans nothing further. Every
 * read takes what its allowance admits, and a job whose allowance is spent answers where the
 * next resumes.
 */
export class Fan {
  readonly #allowance: Allowance;
  readonly #holders: Holders;
  readonly #flags: Flags<MutationCtx>;

  constructor(private readonly ctx: MutationCtx) {
    this.#allowance = new Allowance(ctx);
    this.#holders = new Holders(ctx, this.#allowance);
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
    let { row, held, shape, replica, walk } = at ?? {
      row: 0,
      held: false,
      shape: null,
      replica: null,
    };
    for (; row < rows.length; row += 1, held = false, shape = null, replica = null) {
      const changed = rows[row];
      if (changed === undefined) break;
      if (!held) {
        if (!(await this.#held(changed))) return { row, held, shape, replica };
        held = true;
      }
      if (changed.keys.length === 0) continue;
      const keys = new Map(changed.keys.map(({ field, key }) => [field, key]));
      if (await this.#allowance.spent())
        return { row, held, shape, replica, ...(walk && { walk }) };
      let described = await (shape === null
        ? this.#shape(changed.table, undefined)
        : this.#exact(changed.table, shape));
      for (; described !== null; replica = null) {
        shape = { index: described.index, length: described.length };
        const target = Fan.#target(keys, described);
        while (target !== undefined) {
          if (await this.#allowance.spent())
            return { row, held, shape, replica, ...(walk && { walk }) };
          let replicaId = walk?.replicaId;
          if (replicaId === undefined) {
            const next = await this.ctx.db
              .query("holders")
              .withIndex(INDEX, (q) =>
                replica === null
                  ? q.eq("topic", target.topic)
                  : q.eq("topic", target.topic).gt("replicaId", replica),
              )
              .first();
            if (next === null) break;
            replicaId = next.replicaId;
          }
          const left = await this.#containing(target.topic, replicaId, target.key, walk);
          walk = undefined;
          if (left !== null) return { row, held, shape, replica, walk: { replicaId, ...left } };
          replica = replicaId;
        }
        if (await this.#allowance.spent()) return { row, held, shape, replica };
        described = await this.#shape(changed.table, shape);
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
   * Dirties the pages the table's holders reach, up to `TOUCH_HOLDERS` as its allowance admits,
   * as a write to each of their topics would; whether any remain. Found holders are deleted, so
   * the next slice starts where this one stopped with no cursor.
   */
  async touch(table: string): Promise<boolean> {
    const room = await this.#allowance.room(TOUCH_HOLDERS);
    if (room === 0) return true;
    const held = await this.ctx.db
      .query("holders")
      .withIndex("by_table", (q) => q.eq("table", table))
      .take(room);
    for (const holder of held) {
      if (await this.#allowance.spent()) return true;
      await this.#hit(holder);
    }
    return held.length === room;
  }

  /** Every holder of the row's own topic; false when the budget ran out first. */
  async #held(changed: ChangedRow): Promise<boolean> {
    const topic = IndexKey.topic([changed.table, null, changed.id]).slice().buffer;
    for (;;) {
      const room = await this.#allowance.room(ROW_HOLDERS);
      if (room === 0) return false;
      const held = await this.ctx.db
        .query("holders")
        .withIndex(INDEX, (q) => q.eq("topic", topic))
        .take(room);
      for (const holder of held) {
        if (await this.#allowance.spent()) return false;
        await this.#hit(holder);
      }
      if (held.length < room) return true;
    }
  }

  /**
   * Dirties each of one replica's holders on `topic` whose own range contains `key`: those in the
   * tree whose root starts nearest below it, found by descending from that root into the one
   * child whose range holds the key, and those reading from the topic's beginning. A replica's
   * roots on one topic are disjoint, and so are a node's children, so no other node can hold a
   * holder of the key. Answers where the walk resumes when the budget ran out first, else `null`.
   */
  async #containing(
    topic: ArrayBuffer,
    replicaId: string,
    key: ArrayBuffer,
    from: Walk | undefined,
  ): Promise<Walk | null> {
    const reached = (range: Range): boolean =>
      IndexKey.compare(new Uint8Array(key), new Uint8Array(range.hi)) <= 0;
    // The node whose range holds the key among the children of `parent`, or among the roots.
    const below = async (parent: Id<"clusters"> | null): Promise<Id<"clusters"> | null> => {
      const nearest = await this.ctx.db
        .query("clusters")
        .withIndex(CLUSTERS, (q) =>
          q.eq("topic", topic).eq("replicaId", replicaId).eq("parent", parent).lt("lo", key),
        )
        .order("desc")
        .first();
      return nearest !== null && reached(nearest) ? nearest._id : null;
    };
    let cluster = from === undefined ? await below(null) : from.cluster;
    let after = from?.after ?? null;
    while (cluster !== null) {
      const node = cluster;
      for (;;) {
        const room = await this.#allowance.room(ROW_HOLDERS);
        if (room === 0 || (await this.#allowance.spent())) return { cluster: node, after };
        const start = after;
        const members = await this.ctx.db
          .query("holders")
          .withIndex("by_cluster", (q) =>
            start === null
              ? q.eq("cluster", node)
              : q.eq("cluster", node).gt("_creationTime", start),
          )
          .take(room);
        for (const member of members) {
          if (await this.#allowance.spent()) return { cluster: node, after };
          if (Holders.holds(member, key)) await this.#hit(member);
          after = member._creationTime;
        }
        if (members.length < room) break;
      }
      cluster = await below(node);
      after = null;
    }
    // Reads from the topic's beginning, widest first: each one whose `hi` reaches the key holds it.
    for (;;) {
      if (await this.#allowance.spent()) return { cluster: null, after: null };
      const next = await this.ctx.db
        .query("holders")
        .withIndex(INDEX, (q) => q.eq("topic", topic).eq("replicaId", replicaId).eq("lo", EMPTY))
        .order("desc")
        .first();
      if (next === null || !reached(next)) return null;
      await this.#hit(next);
    }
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
