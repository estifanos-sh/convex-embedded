import { v, type Infer } from "convex/values";

import { hostedError } from "../lib/error";
import { Hasher, Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import { DocumentSize } from "../lib/size";
import { Meter } from "./meter";
import { Flags, type Building } from "./flags";
import { Holders } from "./holders";
import { Pass } from "./pass";
import type { Doc, Id, MutationCtx, QueryCtx } from "./server";
import { WIRE_INBOX_PAGES, WIRE_PAGE_ROWS } from "../contract/generated";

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
  /** The rows a pending open still owes past `cursor`, which its re-run reads by count. */
  rows: v.optional(v.number()),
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
};

/** A page as it is stored; its dirty flag is a row of its own (`Flags`). */
export const storedPageValidator = v.object({
  identity: v.optional(v.string()),
  replicaId: v.string(),
  epoch: v.number(),
  ...pageFields,
  /** How many buckets its members are kept in (`members`), which an ack finds a row's by. */
  buckets: v.number(),
});

/**
 * A page as a read answers it, with its dirty flag and its members: each row it holds and the
 * hash of the body the replica last took up of it, kept in buckets of their own (`members`), so an
 * ack writes the buckets it changed, never the page.
 */
export const pageValidator = v.object({
  ...storedPageValidator.fields,
  members: v.array(memberValidator),
  dirty: v.boolean(),
});

/** A page as a re-run leaves it, with the holders and shapes its reads name. */
export const pageInputValidator = v.object({
  ...pageFields,
  members: v.array(memberValidator),
  dirty: v.boolean(),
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
type Member = Infer<typeof memberValidator>;
type Page = Doc<"pages"> & { members: Member[]; dirty: boolean };
type Holder = PageInput["holders"][number];

/** Dirty page ids one inbox read answers. */
export const INBOX_PAGES = WIRE_INBOX_PAGES;

/** A page's reads name at most its captured rows and a bounded number of ranges. */
const MAX_HOLDERS = 1_024 + 512;

/**
 * Bytes of reads one page may register. A re-run writes up to six pages in one transaction, each
 * its own document of up to a mebibyte and its holders twice over (a holder, and a cluster
 * spanning it), so this keeps the write within Convex's 16 MiB of data written.
 */
export const PAGE_READ_BYTES = 512 * 1024;

/**
 * Index ranges one page's registration may spend: a lookup and a placement for each read, and a
 * lookup for each shape. A page is registered in a transaction that has run its query, up to
 * `PAGE_LIMITS`' 512 ranges, so this keeps a page re-run alone within Convex's 4,096.
 */
export const PAGE_READ_RANGES = 3_000;

/**
 * The pages a replica holds and the holders that let a write find them. Every call is scoped to
 * one replica of one identity: a page of another is answered as absent.
 */
export class Pages<Ctx extends QueryCtx = QueryCtx> {
  constructor(private readonly ctx: Ctx) {}

  async read(scope: Scope, ids: readonly Id<"pages">[]): Promise<(Page | null)[]> {
    const flags = new Flags(this.ctx);
    return await Promise.all(
      ids.map(async (id) => {
        const page = await this.#owned(scope, id);
        if (page === null) return null;
        const members = (await this.#buckets(id)).flatMap((bucket) => bucket.members);
        return { ...page, members, dirty: (await flags.read(id))?.dirty ?? false };
      }),
    );
  }

  /**
   * Up to `INBOX_PAGES` of the replica's dirty pages at its identity and epoch. One index range
   * holding only those, so pages another identity or epoch keeps under the same replica id never
   * crowd them out, and the subscription that reads it re-runs only when that set changes.
   */
  async inbox(scope: Scope): Promise<Id<"pages">[]> {
    const dirty = await this.ctx.db
      .query("flags")
      .withIndex("by_replicaid_and_identity_and_epoch_and_dirty", (q) =>
        q
          .eq("replicaId", scope.replicaId)
          .eq("identity", scope.identity)
          .eq("epoch", scope.epoch)
          .eq("dirty", true),
      )
      .take(INBOX_PAGES);
    return dirty.map((flag) => flag.pageId);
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
      page.epoch === scope.epoch
      ? page
      : null;
  }

  /**
   * The refusal of a page whose reads cannot be registered in one transaction beside its own
   * query, naming the limit, or `undefined` when they fit: their index-key bytes, and the ranges
   * a read's lookup and placement and a shape's lookup spend.
   */
  static oversize(
    reads: readonly PageInput["holders"][number][],
    shapes: readonly PageInput["shapes"][number][],
  ): string | undefined {
    const bytes = reads.reduce((total, read) => total + DocumentSize.value(read), 0);
    if (bytes > PAGE_READ_BYTES) {
      return (
        `The page's reads hold ${bytes} bytes of index keys, past the ${PAGE_READ_BYTES} one ` +
        "page may register within Convex's limit of 16 MiB of data written in one transaction: " +
        "https://docs.convex.dev/production/state/limits"
      );
    }
    const ranges = 2 * reads.length + new Set(shapes.map(Pages.#shape)).size;
    if (ranges <= PAGE_READ_RANGES) return undefined;
    return (
      `The page's reads take ${ranges} index ranges to register, past the ${PAGE_READ_RANGES} ` +
      "one page may spend within Convex's limit of 4,096 index ranges read in one transaction: " +
      "https://docs.convex.dev/production/state/limits"
    );
  }

  static #shape(this: void, shape: PageInput["shapes"][number]): string {
    return `${shape.table}\u0000${shape.index}\u0000${shape.length}`;
  }

  /**
   * Writes `pages`, the first over `replaces` when given, and answers their ids in order. A page
   * files its reads under its flag's building generation, keeping each holder it still reads,
   * found by its digest, and publishes that generation once every read is filed; the prune pass then
   * deletes the earlier ones, which a write fanned meanwhile reaches without marking the page.
   * Until then the published read set stands, so the page stays found while it is registered.
   */
  async write(
    this: Pages<MutationCtx>,
    scope: Scope,
    replaces: Id<"pages"> | undefined,
    pages: readonly PageInput[],
    grant?: string,
  ): Promise<Id<"pages">[]> {
    const flags = new Flags(this.ctx);
    if (grant !== undefined) {
      const redeemed = await this.ctx.db
        .query("redemptions")
        .withIndex("by_grant", (q) => q.eq("grant", grant))
        .first();
      if (redeemed !== null) {
        // A registration read again after its pages closed (a reopen whose read came back the
        // same) registers anew; one whose pages stand answers them, so a replay registers nothing.
        const standing = await Promise.all(
          redeemed.pages.map((id) => this.ctx.db.get("pages", id)),
        );
        if (standing.every((page) => page !== null)) return redeemed.pages;
        await this.ctx.db.delete("redemptions", redeemed._id);
      }
    }
    const ids: Id<"pages">[] = [];
    const meter = new Meter(this.ctx);
    const placing = new Holders(this.ctx, meter);
    const shapes = new Set<string>();
    // Once the meter is spent, each page left is written dirty and registers nothing, so the
    // device runs it again, alone, in a transaction of its own.
    let registering = true;
    for (const [index, input] of pages.entries()) {
      const { holders, shapes: read, dirty, members, ...page } = input;
      if (holders.length > MAX_HOLDERS)
        throw hostedError("EMBEDDED_INVARIANT", "An embedded page holds too many topics.");
      const buckets = Math.max(1, Math.ceil(members.length / WIRE_PAGE_ROWS));
      const document = { ...scope, ...page, buckets };
      const existing =
        index === 0 && replaces !== undefined ? await this.#owned(scope, replaces) : null;
      if (index === 0 && replaces !== undefined && existing === null) {
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          "An embedded page re-ran a page its replica does not hold.",
        );
      }
      let id: Id<"pages">;
      if (existing === null) id = await this.ctx.db.insert("pages", document);
      else {
        id = existing._id;
        await this.ctx.db.replace("pages", id, document);
      }
      await this.#hold(id, members, buckets, existing !== null);
      const flag = await flags.open({ _id: id, ...scope }, dirty || !registering);
      ids.push(id);
      if (!registering) continue;
      const reads = [...new Map(holders.map((holder) => [Holders.digest(holder), holder]))].sort(
        ([left], [right]) => (left < right ? -1 : left > right ? 1 : 0),
      );
      // A page that never filed a holder has none to keep.
      const fresh = flag.generation < 0 && flag.building === undefined;
      const hasher = new Hasher(Domain.HOLDERS);
      for (const [digest] of reads) hasher.text(digest);
      const set = Hex.encode(hasher.finish());
      const building =
        flag.building?.set === set
          ? flag.building
          : {
              generation: Math.max(flag.generation, flag.building?.generation ?? -1) + 1,
              set,
              through: "",
            };
      const through = (await this.#shapes(meter, shapes, read))
        ? await this.#register(meter, placing, scope.replicaId, id, reads, building, fresh)
        : building.through;
      if (through === undefined) {
        await flags.publish(flag, building.generation);
        if (flag.generation >= 0 || flag.building !== undefined)
          await new Pass(this.ctx).start({ pass: "prune", pageId: id });
      } else {
        await flags.progress(flag, { ...building, through });
        registering = false;
      }
    }
    if (grant !== undefined)
      await this.ctx.db.insert("redemptions", { grant, epoch: scope.epoch, pages: ids });
    return ids;
  }

  /**
   * Files the page's reads, in digest order, under the registration `building`, past the reads it
   * filed already; `undefined` once every read is filed, else the last digest filed. A retry of
   * the same read set skips the filed prefix at no cost and files at least the next read whenever
   * its meter admits one, so its `through` strictly advances until the set is published.
   */
  async #register(
    this: Pages<MutationCtx>,
    meter: Meter,
    placing: Holders,
    replicaId: string,
    pageId: Id<"pages">,
    reads: readonly (readonly [string, Holder])[],
    building: Building,
    fresh: boolean,
  ): Promise<string | undefined> {
    let through = building.through;
    for (const [digest, holder] of reads) {
      if (digest <= through) continue;
      if (await meter.spent()) return through;
      if (fresh || !(await this.#keep(pageId, holder, building.generation))) {
        if (!(await placing.place(replicaId, pageId, holder, building.generation))) return through;
      }
      through = digest;
    }
    return undefined;
  }

  /**
   * Moves the page's holder of `read` to `generation`, once, so the prune after its publication
   * keeps it; whether it held one.
   */
  async #keep(
    this: Pages<MutationCtx>,
    pageId: Id<"pages">,
    read: Holder,
    generation: number,
  ): Promise<boolean> {
    const held = await this.ctx.db
      .query("holders")
      .withIndex("by_pageid_and_digest", (q) =>
        q.eq("pageId", pageId).eq("digest", Holders.digest(read)),
      )
      .first();
    if (held === null || Holders.key(held) !== Holders.key(read)) return false;
    if (held.generation < generation) {
      await this.ctx.db.patch("holders", held._id, { generation });
    }
    return true;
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
   * Deletes a page; its prune pass deletes its holders and members. A page the replica does not
   * hold is already closed.
   */
  async delete(this: Pages<MutationCtx>, scope: Scope, id: Id<"pages">): Promise<boolean> {
    const page = await this.#owned(scope, id);
    if (page === null) return false;
    await new Flags(this.ctx).delete(id);
    await this.ctx.db.delete("pages", id);
    await new Pass(this.ctx).start({ pass: "prune", pageId: id });
    return true;
  }

  /**
   * Registers each shape the call has not yet, as its meter admits; whether it held out.
   */
  async #shapes(
    this: Pages<MutationCtx>,
    meter: Meter,
    seen: Set<string>,
    shapes: PageInput["shapes"],
  ): Promise<boolean> {
    for (const shape of shapes) {
      const name = Pages.#shape(shape);
      if (seen.has(name)) continue;
      if (await meter.spent()) return false;
      seen.add(name);
      const known = await this.ctx.db
        .query("shapes")
        .withIndex("by_table_and_index_and_length", (q) =>
          q.eq("table", shape.table).eq("index", shape.index).eq("length", shape.length),
        )
        .first();
      if (known === null) await this.ctx.db.insert("shapes", shape);
    }
    return true;
  }
}
