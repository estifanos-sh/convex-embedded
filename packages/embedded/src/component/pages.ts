import { v, type Infer } from "convex/values";

import { hostedError } from "../lib/error";
import { IndexKey } from "../server/key";
import type { Doc, Id, MutationCtx, QueryCtx } from "./server";
import { WIRE_INBOX_PAGES } from "../contract/generated";

const orderValidator = v.union(v.literal("asc"), v.literal("desc"));

export const shapeValidator = v.object({
  table: v.string(),
  index: v.string(),
  /** The index's fields, `_creationTime` and the id included, in key order. */
  fields: v.array(v.string()),
  /** How many leading fields the topic pins by equality. */
  length: v.number(),
});

/**
 * What one read inside a page depends on: a `topic` and, within it, the keys `lo < key <= hi` it
 * covered. A row read has no `shape` and empty bounds. The page's one paginated read carries the
 * boundary its successor starts from (`edge`, `null` once done) and how many rows it returned.
 */
export const readValidator = v.object({
  topic: v.bytes(),
  table: v.string(),
  lo: v.bytes(),
  hi: v.bytes(),
  shape: v.optional(shapeValidator),
  page: v.optional(
    v.object({ order: orderValidator, edge: v.union(v.bytes(), v.null()), rows: v.number() }),
  ),
});

/** The row a local pagination cursor stands after: its id and the index values it read there. */
export const boundaryValidator = v.object({
  rowId: v.string(),
  values: v.array(
    v.union(
      v.object({ field: v.string(), value: v.any() }),
      v.object({ field: v.string(), missing: v.literal(true) }),
    ),
  ),
});

const memberValidator = v.object({ table: v.string(), id: v.string(), hash: v.string() });

const pageFields = {
  query: v.string(),
  args: v.any(),
  cursor: v.union(v.string(), v.null()),
  endCursor: v.union(v.string(), v.null()),
  order: v.optional(orderValidator),
  lo: v.optional(v.bytes()),
  hi: v.optional(v.bytes()),
  edge: v.optional(v.union(v.bytes(), v.null())),
  /** The rows a pending open still owes past `cursor`, which its re-run reads by count. */
  rows: v.optional(v.number()),
  /** A device's boundary the page starts past, until a run resolves it to `cursor`. */
  boundary: v.optional(boundaryValidator),
  members: v.array(memberValidator),
  dirty: v.boolean(),
};

export const pageValidator = v.object({
  identity: v.optional(v.string()),
  replicaId: v.string(),
  epoch: v.number(),
  ...pageFields,
});

/** A page as a re-run leaves it, with the holders and shapes its reads name. */
export const pageInputValidator = v.object({
  ...pageFields,
  holders: v.array(v.object({ topic: v.bytes(), table: v.string(), lo: v.bytes(), hi: v.bytes() })),
  shapes: v.array(shapeValidator),
});

export const scopeValidator = {
  identity: v.optional(v.string()),
  replicaId: v.string(),
  epoch: v.number(),
};

export type PageInput = Infer<typeof pageInputValidator>;
type Scope = { identity?: string; replicaId: string; epoch: number };
type Holder = PageInput["holders"][number];

/** Dirty page ids one inbox read answers. */
export const INBOX_PAGES = WIRE_INBOX_PAGES;

/** A page's reads name at most its captured rows and a bounded number of ranges. */
const MAX_HOLDERS = 1_024 + 512;

/**
 * The pages a replica holds and the holders that let a write find them. Every call is scoped to
 * one replica of one identity: a page of another is answered as absent.
 */
export class Pages<Ctx extends QueryCtx = QueryCtx> {
  constructor(private readonly ctx: Ctx) {}

  async read(scope: Scope, ids: readonly Id<"pages">[]): Promise<(Doc<"pages"> | null)[]> {
    return await Promise.all(ids.map((id) => this.#owned(scope, id)));
  }

  /**
   * Up to `INBOX_PAGES` of the replica's dirty pages at its identity and epoch. One index range
   * holding only those, so pages another identity or epoch keeps under the same replica id never
   * crowd them out, and the subscription that reads it re-runs only when that set changes.
   */
  async inbox(scope: Scope): Promise<Id<"pages">[]> {
    const dirty = await this.ctx.db
      .query("pages")
      .withIndex("by_replicaid_and_identity_and_epoch_and_dirty", (q) =>
        q
          .eq("replicaId", scope.replicaId)
          .eq("identity", scope.identity)
          .eq("epoch", scope.epoch)
          .eq("dirty", true),
      )
      .take(INBOX_PAGES);
    return dirty.map((page) => page._id);
  }

  /** The epoch every page belongs to: 0 until `rotate` first runs. */
  async epoch(): Promise<number> {
    return (await this.ctx.db.query("epochs").first())?.epoch ?? 0;
  }

  /**
   * Moves row sync to a fresh epoch and answers the one it left. The epoch is drawn rather than
   * counted: a restore brings back an older counter, which would issue again an epoch that some
   * replica already holds pages at.
   */
  async rotate(this: Pages<MutationCtx>): Promise<{ from: number; to: number }> {
    const current = await this.ctx.db.query("epochs").first();
    const from = current?.epoch ?? 0;
    let to = from;
    while (to === from) to = Math.floor(Math.random() * 2 ** 52);
    if (current === null) await this.ctx.db.insert("epochs", { epoch: to });
    else await this.ctx.db.patch("epochs", current._id, { epoch: to });
    return { from, to };
  }

  async #owned(scope: Scope, id: Id<"pages">): Promise<Doc<"pages"> | null> {
    const page = await this.ctx.db.get("pages", id);
    return page !== null &&
      page.replicaId === scope.replicaId &&
      page.identity === scope.identity &&
      page.epoch === scope.epoch
      ? page
      : null;
  }

  async #holders(id: Id<"pages">): Promise<Doc<"holders">[]> {
    const held = await this.ctx.db
      .query("holders")
      .withIndex("by_pageid", (q) => q.eq("pageId", id))
      .take(MAX_HOLDERS + 1);
    if (held.length > MAX_HOLDERS)
      throw hostedError("EMBEDDED_INVARIANT", "An embedded page holds too many topics.");
    return held;
  }

  /**
   * Writes `pages`, the first over `replaces` when given, and answers their ids in order. A page
   * keeps each holder it still reads, gains the ones it now reads, and drops the rest.
   */
  async write(
    this: Pages<MutationCtx>,
    scope: Scope,
    replaces: Id<"pages"> | undefined,
    pages: readonly PageInput[],
  ): Promise<Id<"pages">[]> {
    const ids: Id<"pages">[] = [];
    for (const [index, input] of pages.entries()) {
      const { holders, shapes, ...page } = input;
      await this.#shapes(shapes);
      const document = { ...scope, ...page };
      const existing =
        index === 0 && replaces !== undefined ? await this.#owned(scope, replaces) : null;
      if (index === 0 && replaces !== undefined && existing === null) {
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          "An embedded page re-ran a page its replica does not hold.",
        );
      }
      if (existing === null) {
        const id = await this.ctx.db.insert("pages", document);
        for (const holder of await this.#placed(scope, id, holders)) {
          await this.#hold(scope, id, holder);
        }
        ids.push(id);
        continue;
      }
      await this.ctx.db.replace("pages", existing._id, document);
      const placed = await this.#placed(scope, existing._id, holders);
      const wanted = new Map(placed.map((holder) => [key(holder), holder]));
      for (const held of await this.#holders(existing._id)) {
        if (!wanted.delete(key(held))) await this.ctx.db.delete("holders", held._id);
      }
      for (const holder of wanted.values()) await this.#hold(scope, existing._id, holder);
      ids.push(existing._id);
    }
    return ids;
  }

  /**
   * The holders a page registers. The fan finds a key's ranges by walking down from the nearest
   * range starting below it and stops at the first that does not reach it, so it relies on one
   * replica's ranges on a topic being disjoint, as one tiling's windows are. A range that would
   * overlap another of the replica's (a second tiling, or two reads of the page itself) registers
   * from the topic's beginning instead, which the fan always reads: an insert anywhere below its
   * end then dirties it.
   */
  async #placed(scope: Scope, pageId: Id<"pages">, holders: readonly Holder[]): Promise<Holder[]> {
    const own = unique(holders);
    const placed: Holder[] = [];
    for (const holder of own) {
      const range = holder.lo.byteLength > 0;
      const overlaps =
        range &&
        (own.some(
          (other) =>
            other !== holder &&
            other.lo.byteLength > 0 &&
            same(other.topic, holder.topic) &&
            crosses(holder, other),
        ) ||
          (await this.#crossed(scope, pageId, holder)));
      placed.push(overlaps ? { ...holder, lo: EMPTY } : holder);
    }
    return unique(placed);
  }

  /**
   * Whether another page's range on the holder's topic overlaps it. The replica's ranges there
   * are disjoint, so the one starting nearest below the holder's end decides.
   */
  async #crossed(scope: Scope, pageId: Id<"pages">, holder: Holder): Promise<boolean> {
    const below = this.ctx.db
      .query("holders")
      .withIndex("by_topic_and_replicaid_and_lo_and_hi", (q) =>
        q.eq("topic", holder.topic).eq("replicaId", scope.replicaId).lt("lo", holder.hi),
      )
      .order("desc");
    for await (const other of below) {
      if (other.lo.byteLength === 0) return false;
      if (other.pageId === pageId) continue;
      return crosses(holder, other);
    }
    return false;
  }

  /** Deletes a page and its holders; a page the replica does not hold is already closed. */
  async delete(this: Pages<MutationCtx>, scope: Scope, id: Id<"pages">): Promise<boolean> {
    const page = await this.#owned(scope, id);
    if (page === null) return false;
    for (const held of await this.#holders(id)) await this.ctx.db.delete("holders", held._id);
    await this.ctx.db.delete("pages", id);
    return true;
  }

  async #hold(
    this: Pages<MutationCtx>,
    scope: Scope,
    pageId: Id<"pages">,
    holder: Holder,
  ): Promise<void> {
    await this.ctx.db.insert("holders", { ...holder, replicaId: scope.replicaId, pageId });
  }

  async #shapes(this: Pages<MutationCtx>, shapes: PageInput["shapes"]): Promise<void> {
    const seen = new Set<string>();
    for (const shape of shapes) {
      const name = `${shape.table}\u0000${shape.index}\u0000${shape.length}`;
      if (seen.has(name)) continue;
      seen.add(name);
      const known = await this.ctx.db
        .query("shapes")
        .withIndex("by_table_and_index_and_length", (q) =>
          q.eq("table", shape.table).eq("index", shape.index).eq("length", shape.length),
        )
        .first();
      if (known === null) await this.ctx.db.insert("shapes", shape);
    }
  }
}

const EMPTY = new ArrayBuffer(0);

function same(left: ArrayBuffer, right: ArrayBuffer): boolean {
  return IndexKey.compare(new Uint8Array(left), new Uint8Array(right)) === 0;
}

/** Whether the ranges `lo < key <= hi` of two holders share a key. */
function crosses(left: Holder, right: Holder): boolean {
  return (
    IndexKey.compare(new Uint8Array(left.lo), new Uint8Array(right.hi)) < 0 &&
    IndexKey.compare(new Uint8Array(right.lo), new Uint8Array(left.hi)) < 0
  );
}

function key(holder: Holder): string {
  return [holder.topic, holder.lo, holder.hi]
    .map((bytes) =>
      Array.from(new Uint8Array(bytes), (byte) => byte.toString(16).padStart(2, "0")).join(""),
    )
    .join(":");
}

function unique(holders: readonly Holder[]): Holder[] {
  return [...new Map(holders.map((holder) => [key(holder), holder])).values()];
}
