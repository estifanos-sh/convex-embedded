import { v, type Infer } from "convex/values";

import { hostedError } from "../lib/error";
import type { Doc, Id, MutationCtx, QueryCtx } from "./server";
import type { Redeemed } from "../../../../docs/spec/sync/pages.yaml";

const orderValidator = v.union(v.literal("asc"), v.literal("desc"));

/**
 * A page's paginated read: its `topic` and, within it, the keys `lo < key <= hi` it covered, the
 * boundary its successor starts from (`edge`, `null` once done) and how many rows it returned.
 */
export const readValidator = v.object({
  topic: v.bytes(),
  table: v.string(),
  lo: v.bytes(),
  hi: v.bytes(),
  page: v.object({ order: orderValidator, edge: v.union(v.bytes(), v.null()), rows: v.number() }),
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

const pageFields = {
  query: v.string(),
  args: v.any(),
  cursor: v.union(v.string(), v.null()),
  endCursor: v.union(v.string(), v.null()),
  order: v.optional(orderValidator),
  lo: v.optional(v.bytes()),
  hi: v.optional(v.bytes()),
  edge: v.optional(v.union(v.bytes(), v.null())),
  /**
   * What a pending or refused page counts past `cursor`: the rows an open still owes, which its re-run reads
   * by count, or, with an end, the rows its last run counted to it, which its re-run reads
   * `PAGE_ROWS` at a time while they are more than twice that.
   */
  rows: v.optional(v.number()),
  /** The row a pending open's device pinned its end past, which its re-run counts its rows to. */
  pin: v.optional(boundaryValidator),
  /** A device's boundary the page starts past, until a run resolves it to `cursor`. */
  boundary: v.optional(boundaryValidator),
  /**
   * The collaborative fields its last run read, each its table and name (`memberKey`): what its
   * next run builds before its handler reads, so a run reads no other field's moves.
   */
  built: v.optional(v.array(v.string())),
  returned: v.optional(v.array(v.string())),
  outlined: v.optional(v.array(v.string())),
  /** A pending page: the rest of a tiling, which its device re-runs to tile it. */
  dirty: v.boolean(),
};

/** A page as it is stored. */
export const storedPageValidator = v.object({
  identity: v.optional(v.string()),
  replicaId: v.string(),
  era: v.number(),
  ...pageFields,
  /** The re-run group last written over it and the pages it wrote. */
  redeemed: v.optional(v.object({ grant: v.string(), pages: v.array(v.id("pages")) })),
});

/** A page as a read leaves it, and as a hold registers it. */
export const pageInputValidator = v.object(pageFields);

export const scopeValidator = {
  identity: v.optional(v.string()),
  replicaId: v.string(),
  era: v.number(),
};

export type PageInput = Infer<typeof pageInputValidator>;
type Scope = { identity?: string; replicaId: string; era: number };

/**
 * The pages a replica holds. Every call is scoped to one replica of one identity: a page of
 * another is answered as absent.
 */
export class Pages<Ctx extends QueryCtx = QueryCtx> {
  constructor(private readonly ctx: Ctx) {}

  async read(scope: Scope, ids: readonly Id<"pages">[]): Promise<(Doc<"pages"> | null)[]> {
    return await Promise.all(ids.map(async (id) => await this.#owned(scope, id)));
  }

  /** The era every page belongs to: 0 until `rotate` first runs. */
  async era(): Promise<number> {
    return (await this.ctx.db.query("eras").first())?.era ?? 0;
  }

  /**
   * Moves row sync to a fresh era and answers the one it left. The era is drawn rather than
   * counted: a restore brings back an older counter, which would issue again an era that some
   * replica already holds pages at.
   */
  async rotate(this: Pages<MutationCtx>): Promise<{ from: number; to: number }> {
    const current = await this.ctx.db.query("eras").first();
    const from = current?.era ?? 0;
    let to = from;
    while (to === from) to = Math.floor(Math.random() * 2 ** 52);
    if (current === null) await this.ctx.db.insert("eras", { era: to });
    else await this.ctx.db.patch("eras", current._id, { era: to });
    return { from, to };
  }

  async #owned(scope: Scope, id: Id<"pages">): Promise<Doc<"pages"> | null> {
    const page = await this.ctx.db.get("pages", id);
    return page !== null &&
      page.replicaId === scope.replicaId &&
      page.identity === scope.identity &&
      page.era === scope.era
      ? page
      : null;
  }

  /** Whether the scope still holds the page a re-run's group replaces. */
  async holds(scope: Scope, replaces: Id<"pages">): Promise<boolean> {
    return (await this.#owned(scope, replaces)) !== null;
  }

  /**
   * The pages a group named by `digest` wrote over `replaces`, while they stand: a replay of a
   * re-run's hold answers them ({@link Redeemed}).
   */
  async replayed(
    scope: Scope,
    replaces: Id<"pages">,
    digest: string,
  ): Promise<Id<"pages">[] | undefined> {
    const redeemed = (await this.#owned(scope, replaces))?.redeemed;
    if (redeemed?.grant !== digest) return undefined;
    const standing = await Promise.all(redeemed.pages.map((id) => this.ctx.db.get("pages", id)));
    return standing.every((page) => page !== null) ? redeemed.pages : undefined;
  }

  /**
   * Writes `pages`, the first over `replaces` when given, and answers their ids in order. A
   * registration group, named by its `digest`, writes once: a replay answers the pages it wrote
   * while they stand, an open's from its redemption, a re-run's from the page it replaced.
   */
  async write(
    this: Pages<MutationCtx>,
    scope: Scope,
    replaces: Id<"pages"> | undefined,
    pages: readonly PageInput[],
    digest: string,
  ): Promise<Id<"pages">[]> {
    if (replaces !== undefined) return await this.#rewrite(scope, replaces, pages, digest);
    const redeemed = await this.ctx.db
      .query("redemptions")
      .withIndex("by_grant", (q) => q.eq("grant", digest))
      .first();
    if (redeemed !== null) {
      // A registration read again after its pages closed (a reopen whose read came back the
      // same) registers anew; one whose pages stand answers them, so a replay registers nothing.
      const standing = await Promise.all(redeemed.pages.map((id) => this.ctx.db.get("pages", id)));
      if (standing.every((page) => page !== null)) return redeemed.pages;
      await this.ctx.db.delete("redemptions", redeemed._id);
    }
    const ids: Id<"pages">[] = [];
    for (const input of pages) ids.push(await this.ctx.db.insert("pages", { ...scope, ...input }));
    await this.ctx.db.insert("redemptions", { grant: digest, era: scope.era, pages: ids });
    return ids;
  }

  /**
   * A re-run's pages, the first over `replaces`, which keeps their grant: a re-run writes no
   * redemption, so a page re-run at every change leaves nothing behind it.
   */
  async #rewrite(
    this: Pages<MutationCtx>,
    scope: Scope,
    replaces: Id<"pages">,
    pages: readonly PageInput[],
    digest: string,
  ): Promise<Id<"pages">[]> {
    const existing = await this.#owned(scope, replaces);
    const [first, ...pieces] = pages;
    if (existing === null || first === undefined) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "An embedded page re-ran a page its replica does not hold.",
      );
    }
    const ids = [replaces];
    for (const input of pieces) ids.push(await this.ctx.db.insert("pages", { ...scope, ...input }));
    await this.ctx.db.replace("pages", replaces, {
      ...scope,
      ...first,
      redeemed: { grant: digest, pages: ids },
    });
    return ids;
  }

  /** Deletes a page. A page the replica does not hold is already closed. */
  async delete(this: Pages<MutationCtx>, scope: Scope, id: Id<"pages">): Promise<boolean> {
    if ((await this.#owned(scope, id)) === null) return false;
    await this.ctx.db.delete("pages", id);
    return true;
  }
}
