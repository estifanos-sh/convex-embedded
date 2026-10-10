import { v, type Infer } from "convex/values";

import { sha256Digest } from "../lib/sha";
import { IndexKey } from "../server/key";
import { Flags } from "./flags";
import { Holders, type Range } from "./holders";
import type { Doc, Id, MutationCtx } from "./server";

/** Rows one fan job takes; a write of more schedules one job per this many. */
export const FAN_ROWS = 1_024;
/**
 * Index ranges and gets one fan job makes before it hands the rest to the next, under Convex's
 * 4,096; a replica whose one page the row reaches costs four.
 */
export const FAN_RANGES = 3_000;
/**
 * Holder documents one fan job reads, hit or not, before it hands the rest to the next: under
 * Convex's 32,000 documents scanned.
 */
const FAN_DOCUMENTS = 8_000;
/**
 * Bytes of holders, clusters and flags one fan job reads before it hands the rest to the next:
 * half of Convex's 16 MiB read, so the slice a check lets through stays within it. A hit reads no
 * page, only its flag.
 */
const FAN_BYTES = 8 * 1024 * 1024;
/** About how many bytes a flag reads as: its ids, scope and flag. */
const FLAG_BYTES = 1_024;
/** Row holders, or cluster members, one range reads at a time. */
const ROW_HOLDERS = 64;
/** Holders one `rows.touch` slice dirties: each reads and deletes it and reads its page's flag. */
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
 * Where a replica's walk of a topic resumes: the cluster whose members it was reading (`null`
 * once it reads the holders from the topic's beginning) and the creation time of the last member
 * read.
 */
const walkValidator = v.object({
  replicaId: v.string(),
  cluster: v.union(v.id("clusters"), v.null()),
  after: v.union(v.number(), v.null()),
});

/**
 * Where a fan job resumes: the row, the stage within it (`-1` its id's holders, else the index
 * of the table's shape), the last replica that shape's topic was scanned past, and the walk of
 * the replica after it when one was cut short. Shapes are only ever inserted, so an index
 * resumed after one lands revisits a shape and never skips one.
 */
export const fanCursorValidator = v.object({
  row: v.number(),
  shape: v.number(),
  replica: v.union(v.string(), v.null()),
  walk: v.optional(walkValidator),
});

export type ChangedRow = Infer<typeof changedRowValidator>;
type FanCursor = Infer<typeof fanCursorValidator>;
type Walk = Omit<Infer<typeof walkValidator>, "replicaId">;
type Holder = Doc<"holders">;

const INDEX = "by_topic_and_replicaid_and_lo_and_hi";
const CLUSTERS = "by_topic_and_replicaid_and_parent_and_lo";
const EMPTY = new ArrayBuffer(0);

/**
 * Finds the holders a write reaches and dirties their pages. A holder found is deleted, so a page
 * whose replica never re-runs it costs each of its topics one hit. It writes only `holders` and
 * `pages`, which no replicated mutation reads, so it fans nothing further.
 */
export class Fan {
  #ranges = 0;
  #scanned = 0;
  #bytes = 0;
  readonly #shapes = new Map<string, Doc<"shapes">[]>();
  readonly #holders: Holders;
  readonly #flags: Flags<MutationCtx>;

  constructor(private readonly ctx: MutationCtx) {
    this.#holders = new Holders(ctx);
    this.#flags = new Flags(ctx);
  }

  /** Runs from `at` until every row is fanned, or answers where the next job resumes. */
  async run(rows: readonly ChangedRow[], at: FanCursor | undefined): Promise<FanCursor | null> {
    let { row, shape, replica, walk } = at ?? { row: 0, shape: -1, replica: null };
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
          if (this.#spent) return { row, shape, replica, ...(walk && { walk }) };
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
            this.#count(next === null ? [] : [next]);
            if (next === null) break;
            replicaId = next.replicaId;
          }
          const left = await this.#containing(target.topic, replicaId, target.key, walk);
          walk = undefined;
          if (left !== null) return { row, shape, replica, walk: { replicaId, ...left } };
          replica = replicaId;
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
    this.#count(held);
    for (const holder of held) await this.#hit(holder);
    return held.length === TOUCH_HOLDERS;
  }

  get #spent(): boolean {
    return this.#ranges >= FAN_RANGES || this.#scanned >= FAN_DOCUMENTS || this.#bytes >= FAN_BYTES;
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
      this.#count(held);
      for (const holder of held) await this.#hit(holder);
      if (held.length < ROW_HOLDERS) return true;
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
      this.#count(nearest === null ? [] : [nearest]);
      return nearest !== null && reached(nearest) ? nearest._id : null;
    };
    let cluster = from === undefined ? await below(null) : from.cluster;
    let after = from?.after ?? null;
    while (cluster !== null) {
      const node = cluster;
      for (;;) {
        if (this.#spent) return { cluster: node, after };
        const start = after;
        const members = await this.ctx.db
          .query("holders")
          .withIndex("by_cluster", (q) =>
            start === null
              ? q.eq("cluster", node)
              : q.eq("cluster", node).gt("_creationTime", start),
          )
          .take(ROW_HOLDERS);
        this.#count(members);
        for (const member of members) {
          if (this.#spent) return { cluster: node, after };
          if (Holders.holds(member, key)) await this.#hit(member);
          after = member._creationTime;
        }
        if (members.length < ROW_HOLDERS) break;
      }
      cluster = await below(node);
      after = null;
    }
    // Reads from the topic's beginning, widest first: each one whose `hi` reaches the key holds it.
    for (;;) {
      if (this.#spent) return { cluster: null, after: null };
      const next = await this.ctx.db
        .query("holders")
        .withIndex(INDEX, (q) => q.eq("topic", topic).eq("replicaId", replicaId).eq("lo", EMPTY))
        .order("desc")
        .first();
      this.#count(next === null ? [] : [next]);
      if (next === null || !reached(next)) return null;
      await this.#hit(next);
    }
  }

  /** Counts one index range or get and the documents it read. */
  #count(documents: readonly ({ topic: ArrayBuffer } & Range)[]): void {
    this.#ranges += 1;
    this.#scanned += documents.length;
    for (const document of documents) this.#bytes += Holders.bytes(document);
  }

  async #hit(holder: Holder): Promise<void> {
    const cluster = await this.#holders.remove(holder);
    if (holder.cluster !== undefined) this.#count(cluster === null ? [] : [cluster]);
    await this.#flags.mark(holder.pageId);
    this.#ranges += 1;
    this.#bytes += FLAG_BYTES;
  }

  async #tableShapes(table: string): Promise<Doc<"shapes">[]> {
    const known = this.#shapes.get(table);
    if (known !== undefined) return known;
    const shapes = await this.ctx.db
      .query("shapes")
      .withIndex("by_table_and_index_and_length", (q) => q.eq("table", table))
      .collect();
    this.#ranges += 1;
    this.#scanned += shapes.length;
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
