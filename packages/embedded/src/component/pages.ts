import { v, type Infer } from "convex/values";

import { hostedError } from "../lib/error";
import type { Meter } from "./meter";
import { Pass } from "./pass";
import type { Doc, Id, MutationCtx, QueryCtx } from "./server";
import { WIRE_PAGE_ROWS } from "../contract/generated";
import type { Lean, Redeemed } from "../../../../docs/spec/sync/pages.yaml";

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

export const memberValidator = v.object({ table: v.string(), id: v.string(), hash: v.string() });

/** A bucket of a page's members, as its `members` row holds it (`Pages`). */
export const memberBucketValidator = v.object({
  pageId: v.id("pages"),
  bucket: v.number(),
  members: v.array(memberValidator),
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
   * The base its members and result part stand at: one on for each `ack` applied, and as a read
   * writes them, 0 for a page it opens and two past the base it replaces for one it re-runs, a
   * base no replica holding the page it replaces can hold. A watch's answer names the base it
   * was made against, and the replica takes it up only over the base it holds.
   */
  base: v.number(),
  /**
   * The digest of the result part the replica last took up (`resultPart`): a watch's answer
   * carries the part only when its own differs.
   */
  result: v.optional(v.string()),
  /**
   * The collaborative fields its last run read, each its table and name (`memberKey`): what its
   * next run builds before its handler reads, so a run reads no other field's moves.
   */
  built: v.optional(v.array(v.string())),
  returned: v.optional(v.array(v.string())),
  outlined: v.optional(v.array(v.string())),
  /** A pending page: the rest of a tiling, which its watch answers split until a re-run tiles it. */
  dirty: v.boolean(),
};

/** A page as it is stored. */
export const storedPageValidator = v.object({
  identity: v.optional(v.string()),
  replicaId: v.string(),
  era: v.number(),
  ...pageFields,
  /** How many buckets its members are kept in (`members`), which an ack finds a row's by. */
  buckets: v.number(),
  /** The re-run group last written over it and the pages it wrote. */
  redeemed: v.optional(v.object({ grant: v.string(), pages: v.array(v.id("pages")) })),
});

/**
 * A page as a read answers it, with its members: each row it holds and the hash of the body the
 * replica last took up of it, kept in buckets of their own (`members`), so an ack writes the
 * buckets it changed, never the page.
 */
export const pageValidator = v.object({
  ...storedPageValidator.fields,
  members: v.array(memberValidator),
});

/** A page as a read leaves it. */
export const pageInputValidator = v.object({
  ...pageFields,
  members: v.array(memberValidator),
});

const { members: _members, ...registeredFields } = pageInputValidator.fields;

/**
 * A page a read registers, as `embedded:page` `hold` names it: its record but for its members,
 * which the replica rebuilds from the page's answer, each member and, for a row whose body the
 * answer carried, its member hash ({@link Lean}). A row the answer left out is held at the hash the
 * page it replaces holds it at. The registration carries no `members`, so each fact goes down once,
 * in the answer, and up once, in the hold.
 */
export const registeredValidator = v.object({
  ...registeredFields,
  members: v.optional(
    v.array(v.object({ table: v.string(), id: v.string(), hash: v.optional(v.string()) })),
  ),
});

export const scopeValidator = {
  identity: v.optional(v.string()),
  replicaId: v.string(),
  era: v.number(),
};

export type PageInput = Infer<typeof pageInputValidator>;
export type Registered = Infer<typeof registeredValidator>;
type Scope = { identity?: string; replicaId: string; era: number };
type Member = Infer<typeof memberValidator>;
type Page = Doc<"pages"> & { members: Member[] };

/**
 * The pages a replica holds. Every call is scoped to one replica of one identity: a page of
 * another is answered as absent.
 */
export class Pages<Ctx extends QueryCtx = QueryCtx> {
  constructor(private readonly ctx: Ctx) {}

  async read(scope: Scope, ids: readonly Id<"pages">[]): Promise<(Page | null)[]> {
    return await Promise.all(
      ids.map(async (id) => {
        const page = await this.#owned(scope, id);
        if (page === null) return null;
        const members = (await this.#buckets(id)).flatMap((bucket) => bucket.members);
        return { ...page, members };
      }),
    );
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

  /**
   * Deletes the members of a page that is gone, a slice within `meter`; whether any are left.
   */
  async forget(this: Pages<MutationCtx>, meter: Meter, pageId: Id<"pages">): Promise<boolean> {
    for (;;) {
      if (await meter.spent()) return true;
      const bucket = await this.ctx.db
        .query("members")
        .withIndex("by_pageid_and_bucket", (q) => q.eq("pageId", pageId))
        .first();
      if (bucket === null) return false;
      await this.ctx.db.delete("members", bucket._id);
    }
  }

  /** The member buckets of a page, in bucket order. */
  async #buckets(pageId: Id<"pages">): Promise<Doc<"members">[]> {
    return await this.ctx.db
      .query("members")
      .withIndex("by_pageid_and_bucket", (q) => q.eq("pageId", pageId))
      .collect();
  }

  /**
   * The bucket of `buckets` a page holds a row's member in: by an FNV-1a hash of its table and id,
   * so an ack finds it without reading the page's other buckets.
   */
  static #bucket(this: void, table: string, id: string, buckets: number): number {
    let hash = 0x811c9dc5;
    for (const text of [table, "\u0000", id])
      for (let at = 0; at < text.length; at += 1)
        hash = Math.imul(hash ^ text.charCodeAt(at), 0x01000193) >>> 0;
    return hash % buckets;
  }

  /**
   * Writes a page's members in buckets of about `PAGE_ROWS`, the rows of one page piece, so an
   * ack rewrites about one piece's members for each bucket it touches, never the page. A page it
   * replaces keeps the bucket rows it reuses.
   */
  async #hold(
    this: Pages<MutationCtx>,
    pageId: Id<"pages">,
    members: readonly Member[],
    buckets: number,
    replacing: boolean,
  ): Promise<void> {
    const filled: Member[][] = Array.from({ length: buckets }, () => []);
    for (const member of members)
      filled[Pages.#bucket(member.table, member.id, buckets)]?.push(member);
    const held = replacing ? await this.#buckets(pageId) : [];
    for (const [bucket, list] of filled.entries()) {
      const before = held[bucket];
      if (before === undefined)
        await this.ctx.db.insert("members", { pageId, bucket, members: list });
      else await this.ctx.db.replace("members", before._id, { pageId, bucket, members: list });
    }
    for (const gone of held.slice(buckets)) await this.ctx.db.delete("members", gone._id);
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

  /** A held group's pages, each member hashed ({@link Lean}); none once `replaces` moved. */
  async registered(
    scope: Scope,
    replaces: Id<"pages"> | undefined,
    pages: readonly Registered[],
  ): Promise<PageInput[] | undefined> {
    const prior = new Map<string, Member>();
    if (replaces !== undefined) {
      const [replaced] = await this.read(scope, [replaces]);
      if (replaced === null || replaced === undefined || replaced.base + 2 !== pages[0]?.base)
        return undefined;
      for (const member of replaced.members) prior.set(`${member.table}\u0000${member.id}`, member);
    }
    return pages.map(({ members: registered, ...page }) => ({
      ...page,
      members: (registered ?? []).map(({ table, id, hash }) => {
        const held = hash ?? prior.get(`${table}\u0000${id}`)?.hash;
        if (held === undefined) {
          throw hostedError(
            "EMBEDDED_INVALID_ARGUMENT",
            "An embedded page registration names a member with no hash.",
          );
        }
        return { table, id, hash: held };
      }),
    }));
  }

  /**
   * The pages a group named by `digest` wrote over `replaces`, while they stand: a replay of a
   * re-run's hold answers them before its base is checked, since the write moved it
   * ({@link Redeemed}).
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
    for (const input of pages) ids.push(await this.#insert(scope, input));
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
    for (const input of pieces) ids.push(await this.#insert(scope, input));
    const { members, ...page } = first;
    const buckets = Pages.#count(members);
    await this.ctx.db.replace("pages", replaces, {
      ...scope,
      ...page,
      buckets,
      redeemed: { grant: digest, pages: ids },
    });
    await this.#hold(replaces, members, buckets, true);
    return ids;
  }

  async #insert(this: Pages<MutationCtx>, scope: Scope, input: PageInput): Promise<Id<"pages">> {
    const { members, ...page } = input;
    const buckets = Pages.#count(members);
    const id = await this.ctx.db.insert("pages", { ...scope, ...page, buckets });
    await this.#hold(id, members, buckets, false);
    return id;
  }

  static #count(this: void, members: readonly Member[]): number {
    return Math.max(1, Math.ceil(members.length / WIRE_PAGE_ROWS));
  }

  /**
   * Applies what a replica took up of a page's answer to the members the answer was made against,
   * which stand at `base`: each `changed` row takes the hash of the body it carried, each
   * `removed` row leaves, a `result` the answer carried becomes the part the page's next answer
   * is made against, and the base moves on by one, as the replica's store already holds it. It
   * rewrites only the member buckets of the rows it names, never the page's others. The
   * replica takes up no later answer of the page until this is answered and the watch has run
   * after it, so the page's next answer carries only the rows that changed since. A page whose
   * base has moved (a re-run wrote it again) is not the one the answer was made against, and a
   * page the replica does not hold is already closed: neither changes.
   */
  async acknowledge(
    this: Pages<MutationCtx>,
    scope: Scope,
    id: Id<"pages">,
    base: number,
    changed: readonly { table: string; rowId: string; hash: string }[],
    removed: readonly { table: string; rowId: string }[],
    result: string | undefined,
  ): Promise<void> {
    const page = await this.#owned(scope, id);
    if (page === null || page.base !== base) return;
    const touched = new Map<number, { held: Id<"members"> | null; members: Map<string, Member> }>();
    const bucket = async (table: string, rowId: string) => {
      const at = Pages.#bucket(table, rowId, page.buckets);
      let found = touched.get(at);
      if (found === undefined) {
        const held = await this.ctx.db
          .query("members")
          .withIndex("by_pageid_and_bucket", (q) => q.eq("pageId", id).eq("bucket", at))
          .unique();
        found = {
          held: held?._id ?? null,
          members: new Map(
            (held?.members ?? []).map((member) => [`${member.table}\u0000${member.id}`, member]),
          ),
        };
        touched.set(at, found);
      }
      return found.members;
    };
    for (const { table, rowId } of removed)
      (await bucket(table, rowId)).delete(`${table}\u0000${rowId}`);
    for (const { table, rowId, hash } of changed)
      (await bucket(table, rowId)).set(`${table}\u0000${rowId}`, { table, id: rowId, hash });
    for (const [at, { held, members }] of touched) {
      const document = { pageId: id, bucket: at, members: [...members.values()] };
      if (held === null) await this.ctx.db.insert("members", document);
      else await this.ctx.db.replace("members", held, document);
    }
    await this.ctx.db.patch("pages", id, {
      base: base + 1,
      ...(result === undefined ? {} : { result }),
    });
  }

  /**
   * Deletes a page; its prune pass deletes its members. A page the replica does not hold is
   * already closed.
   */
  async delete(this: Pages<MutationCtx>, scope: Scope, id: Id<"pages">): Promise<boolean> {
    const page = await this.#owned(scope, id);
    if (page === null) return false;
    await this.ctx.db.delete("pages", id);
    await new Pass(this.ctx).start({ pass: "prune", pageId: id });
    return true;
  }
}
