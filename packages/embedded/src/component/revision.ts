import type { IndexRange, PaginationOptions } from "convex/server";
import { paginator } from "convex-helpers/server/pagination";

import { WIRE_BLOB_CHUNK_BYTES, WIRE_CHECKPOINT_MAX_BYTES } from "../contract/generated";
import { bytesHash, hashValue } from "../lib/hash";
import { rekeyUpdate } from "../merge/rekey";
import { Blobs } from "./blob";
import { Checkpoints } from "./merge/checkpoint";
import { Clock } from "./merge/clock";
import { clockEncode, FieldEngine, type MergeKind } from "./merge/engine";
import { Fields, MAX_MERGE_FIELDS_PER_ROW } from "./merge/field";
import { Lineage } from "./merge/lineage";
import { revisionKey } from "./model";
import schema from "./schema";
import type { Doc, Id, MutationCtx, QueryCtx } from "./server";
import { read as readTime } from "./time";

type Revision = Doc<"revisions">;
type Origin = Revision["origin"];
type Snapshot = { field: string; kind: MergeKind; bytes: ArrayBuffer; hash: string };
type Where = {
  table?: string;
  rowId?: string;
  origin?: Origin;
  status?: Revision["status"];
  createdBefore?: number;
};

/** A revision folds a field's whole tail; the bound matches what one push may verify. */
const MAX_SNAPSHOT_EFFECTS = 8_191;
const MAX_DELETE = 1024;
const MAX_LINEAGE = 256;

/**
 * The retained revisions of the application's rows: each a plain value or a deletion, with a
 * snapshot of every collaborative field the row held when it was taken.
 */
export class Revisions<Ctx extends QueryCtx = QueryCtx> {
  constructor(private readonly ctx: Ctx) {}

  async get(table: string, rowId: string, revId: string) {
    const row = await this.#read(table, rowId, revId);
    return row ? await this.#value(row) : null;
  }

  async list(where: Where, paginationOpts: PaginationOptions) {
    const page = await this.#stream(where).paginate(paginationOpts);
    return {
      page: await Promise.all(page.page.map((row) => this.#value(row))),
      isDone: page.isDone,
      continueCursor: page.continueCursor,
    };
  }

  /** The snapshots a restore of this revision would write, with their bytes. */
  async snapshots(table: string, rowId: string, revId: string): Promise<Snapshot[]> {
    const row = await this.#read(table, rowId, revId);
    if (!row) throw new Error("Revision not found.");
    const blobs = new Blobs(this.ctx);
    return await Promise.all(
      (await this.#links(row.revId)).map(async (link) => {
        const blobId = link.blobId ?? (await this.#checkpointBlob(link.checkpointId));
        if (!blobId) throw new Error("Revision merge checkpoint is unavailable.");
        const bytes = await blobs.read(blobId);
        return { field: link.field, kind: link.kind, bytes, hash: await bytesHash(bytes) };
      }),
    );
  }

  /**
   * Retain a revision. Its snapshots are the row's live fields folded now unless given; with
   * `idempotent`, a revision already holding the same value and snapshots is returned instead.
   */
  async create(
    this: Revisions<MutationCtx>,
    args: {
      table: string;
      rowId: string;
      value?: unknown;
      deleted: boolean;
      origin: Origin;
      replay?: { mutationId: string; ordinal: number; createdAt: number };
      idempotent?: boolean;
      groupId?: string;
      snapshots?: Snapshot[];
    },
  ) {
    const snapshots = args.snapshots ?? (await this.#live(args.table, args.rowId));
    if (snapshots.length > MAX_MERGE_FIELDS_PER_ROW)
      throw new Error("Revision has too many merge fields.");
    for (const item of snapshots) {
      if ((await bytesHash(item.bytes)) !== item.hash)
        throw new Error("merge revision snapshot hash does not match its bytes.");
    }
    const fingerprint = await hashValue({
      deleted: args.deleted,
      value: args.deleted ? null : args.value,
      merge: snapshots.map(({ field, kind, hash }) => ({ field, kind, hash })),
    });
    if (args.idempotent) {
      const existing = await this.ctx.db
        .query("revisions")
        .withIndex("by_table_and_rowid_and_fingerprint", (q) =>
          q.eq("table", args.table).eq("rowId", args.rowId).eq("fingerprint", fingerprint),
        )
        .unique();
      if (existing) return await this.#value(existing);
    }
    const revId = crypto.randomUUID();
    const createdAt = args.replay?.createdAt ?? readTime();
    await this.ctx.db.insert("revisions", {
      key: revisionKey(createdAt, revId),
      revId,
      groupId: args.groupId ?? crypto.randomUUID(),
      table: args.table,
      rowId: args.rowId,
      origin: args.origin,
      status: "retained",
      ...(args.value === undefined ? {} : { value: args.value }),
      deleted: args.deleted,
      fingerprint,
      createdAt,
    });
    const blobs = new Blobs(this.ctx);
    for (const item of snapshots) {
      const blobId = await blobs.write(item.bytes, item.hash);
      await this.ctx.db.insert("snapshots", { revId, field: item.field, kind: item.kind, blobId });
    }
    const row = await this.#read(args.table, args.rowId, revId);
    if (!row) throw new Error("Created revision was not readable.");
    return await this.#value(row);
  }

  /**
   * Make a retained revision the row's active one. Each snapshot opens a new epoch of its field
   * whose checkpoint is the snapshot rekeyed to that epoch; the restored groups are the epoch's
   * clock, so the next group any replica authors stands on them.
   */
  async restore(this: Revisions<MutationCtx>, table: string, rowId: string, revId: string) {
    const target = await this.#read(table, rowId, revId);
    if (!target) throw new Error("Revision not found.");
    if (target.status === "active") return await this.#value(target);
    const blobs = new Blobs(this.ctx);
    const fields = new Fields(this.ctx);
    const lineage = new Lineage(this.ctx);
    for (const link of await this.#links(target.revId)) {
      const blobId = link.blobId ?? (await this.#checkpointBlob(link.checkpointId));
      const kept = blobId ? await blobs.read(blobId) : undefined;
      if (!kept) throw new Error("Revision CRDT state is unavailable.");
      const address = { table, rowId, field: link.field };
      let field = await fields.read(address);
      const prior = await lineage.read(address);
      const epoch = field ? field.epoch + 1 : prior ? prior.epoch + 1 : 0;
      await lineage.ensure(address, epoch);
      const bytes =
        kept.byteLength > 0 ? rekeyUpdate(new Uint8Array(kept), BigInt(epoch)).buffer : kept;
      const hash = await bytesHash(bytes);
      if (field) {
        await this.ctx.db.patch("fields", field._id, {
          epoch,
          detached: false,
          updatedAt: readTime(),
        });
        field = { ...field, epoch, detached: false };
      } else field = await fields.create(address, link.kind, epoch);
      const engine = new FieldEngine();
      if (bytes.byteLength > 0) engine.import(bytes);
      await new Checkpoints(this.ctx).write(field, {
        blobId: await blobs.write(bytes, hash),
        bytes: bytes.byteLength,
        hash,
        clock: clockEncode(engine.exportClock()),
      });
      await new Clock(this.ctx, field).append(`restore:${revId}`, engine.groupHeights());
    }
    const active = await this.ctx.db
      .query("revisions")
      .withIndex("by_table_and_rowid_and_status", (q) =>
        q.eq("table", table).eq("rowId", rowId).eq("status", "active"),
      )
      .take(2);
    if (active.length > 1 && active.some((row) => row._id !== target._id))
      throw new Error("Revision active state is inconsistent.");
    let prior: Revision | undefined;
    for (const row of active)
      if (row._id !== target._id) {
        await this.ctx.db.patch("revisions", row._id, { status: "retained" });
        prior = row;
      }
    const parentRevId =
      prior && (await this.#lineage(prior.parentRevId, target.revId)) === "unreached"
        ? prior.revId
        : target.parentRevId;
    await this.ctx.db.patch("revisions", target._id, { status: "active", parentRevId });
    return await this.#value({ ...target, status: "active", parentRevId });
  }

  /** Delete a retained revision and up to `numItems` rows of its snapshots. */
  async remove(
    this: Revisions<MutationCtx>,
    table: string,
    rowId: string,
    revId: string,
    numItems: number,
  ): Promise<{ deleted: number; isDone: boolean }> {
    const row = await this.ctx.db
      .query("revisions")
      .withIndex("by_revid", (q) => q.eq("revId", revId))
      .unique();
    if (row && (row.table !== table || row.rowId !== rowId)) return { deleted: 0, isDone: true };
    if (row?.status === "active") throw new Error("The active revision cannot be removed.");
    let removed = 0;
    if (row) {
      await this.ctx.db.delete("revisions", row._id);
      removed = 1;
    }
    const limit = Math.min(MAX_DELETE, Math.max(1, numItems));
    let deleted = 0;
    while (deleted < limit) {
      const [link] = await this.ctx.db
        .query("snapshots")
        .withIndex("by_revid", (q) => q.eq("revId", revId))
        .take(1);
      if (!link) return { deleted: removed + deleted, isDone: true };
      const result = await this.#unlink(link, limit - deleted);
      deleted += result.deleted;
      if (!result.isDone) return { deleted: removed + deleted, isDone: false };
    }
    const [remaining] = await this.ctx.db
      .query("snapshots")
      .withIndex("by_revid", (q) => q.eq("revId", revId))
      .take(1);
    return { deleted: removed + deleted, isDone: remaining === undefined };
  }

  async #read(table: string, rowId: string, revId: string): Promise<Revision | null> {
    const row = await this.ctx.db
      .query("revisions")
      .withIndex("by_revid", (q) => q.eq("revId", revId))
      .unique();
    return row?.table === table && row.rowId === rowId ? row : null;
  }

  async #links(revId: string): Promise<Doc<"snapshots">[]> {
    const links = await this.ctx.db
      .query("snapshots")
      .withIndex("by_revid", (q) => q.eq("revId", revId))
      .take(MAX_MERGE_FIELDS_PER_ROW + 1);
    if (links.length > MAX_MERGE_FIELDS_PER_ROW)
      throw new Error("Revision has too many merge fields.");
    return links;
  }

  async #checkpointBlob(checkpointId: Id<"checkpoints"> | undefined) {
    const checkpoint = checkpointId ? await this.ctx.db.get("checkpoints", checkpointId) : null;
    return checkpoint?.state === "ready" ? checkpoint.blobId : undefined;
  }

  async #value(row: Revision) {
    const blobs = new Blobs(this.ctx);
    const links = await this.ctx.db
      .query("snapshots")
      .withIndex("by_revid", (q) => q.eq("revId", row.revId))
      .take(MAX_MERGE_FIELDS_PER_ROW + 1);
    return {
      revId: row.revId,
      groupId: row.groupId,
      table: row.table,
      rowId: row.rowId,
      origin: row.origin,
      status: row.status,
      parentRevId: row.parentRevId,
      createdAt: row.createdAt,
      deleted: row.deleted,
      value: row.value,
      merge: await Promise.all(
        links.map(async (link) => {
          const blobId = link.blobId ?? (await this.#checkpointBlob(link.checkpointId));
          if (!blobId) throw new Error("Revision checkpoint is unavailable.");
          return { field: link.field, kind: link.kind, hash: await blobs.hash(blobId) };
        }),
      ),
    };
  }

  /** Every live field of the row folded into a snapshot. */
  async #live(table: string, rowId: string): Promise<Snapshot[]> {
    const fields = new Fields(this.ctx);
    const rows = await fields.list(table, rowId);
    if (rows === undefined) throw new Error("Revision has too many merge fields.");
    return await Promise.all(
      rows
        .filter((field) => !field.detached)
        .map(async (field) => {
          const folded = await fields.fold(field, {
            chunks: WIRE_CHECKPOINT_MAX_BYTES / WIRE_BLOB_CHUNK_BYTES,
            effects: MAX_SNAPSHOT_EFFECTS,
          });
          const bytes = folded.bytes === null ? new ArrayBuffer(0) : folded.bytes.buffer;
          return { field: field.field, kind: field.kind, bytes, hash: await bytesHash(bytes) };
        }),
    );
  }

  async #lineage(
    parentRevId: string | undefined,
    targetRevId: string,
  ): Promise<"reaches" | "unreached" | "unknown"> {
    const seen = new Set<string>();
    let cursor = parentRevId;
    while (cursor !== undefined && !seen.has(cursor)) {
      const revId = cursor;
      if (revId === targetRevId) return "reaches";
      if (seen.size >= MAX_LINEAGE) return "unknown";
      seen.add(revId);
      const row = await this.ctx.db
        .query("revisions")
        .withIndex("by_revid", (q) => q.eq("revId", revId))
        .unique();
      cursor = row?.parentRevId;
    }
    return "unreached";
  }

  async #unlink(
    this: Revisions<MutationCtx>,
    link: Doc<"snapshots">,
    limit: number,
  ): Promise<{ deleted: number; isDone: boolean }> {
    const { blobId } = link;
    if (!blobId) {
      await this.ctx.db.delete("snapshots", link._id);
      return { deleted: 1, isDone: true };
    }
    const [checkpoints, revisions] = await Promise.all([
      this.ctx.db
        .query("checkpoints")
        .withIndex("by_blobid", (q) => q.eq("blobId", blobId))
        .take(1),
      this.ctx.db
        .query("snapshots")
        .withIndex("by_blobid", (q) => q.eq("blobId", blobId))
        .take(2),
    ]);
    if (checkpoints[0] || revisions.some((reference) => reference._id !== link._id)) {
      await this.ctx.db.delete("snapshots", link._id);
      return { deleted: 1, isDone: true };
    }
    const blob = await this.ctx.db.get(blobId);
    if (blob) await this.ctx.db.delete("blobs", blob._id);
    const chunks = await this.ctx.db
      .query("chunks")
      .withIndex("by_blobid_and_ordinal", (q) => q.eq("blobId", blobId))
      .take(limit + 1);
    const page = chunks.slice(0, limit);
    for (const chunk of page) await this.ctx.db.delete("chunks", chunk._id);
    if (chunks.length > page.length)
      return { deleted: page.length + (blob ? 1 : 0), isDone: false };
    await this.ctx.db.delete("snapshots", link._id);
    return { deleted: page.length + (blob ? 2 : 1), isDone: true };
  }

  #stream(where: Where) {
    const revisions = paginator(this.ctx.db, schema).query("revisions");
    // Narrowed consts stay narrowed inside the index callbacks; the fields of `where` would not.
    const { table, rowId, status, origin, createdBefore } = where;
    const before = (range: IndexRange & { lt(field: "createdAt", value: number): IndexRange }) =>
      createdBefore === undefined ? range : range.lt("createdAt", createdBefore);
    if (table !== undefined && rowId !== undefined) {
      if (status !== undefined && origin !== undefined)
        return revisions
          .withIndex("by_table_rowid_status_origin_createdat", (q) =>
            before(
              q.eq("table", table).eq("rowId", rowId).eq("status", status).eq("origin", origin),
            ),
          )
          .order("desc");
      if (status !== undefined)
        return revisions
          .withIndex("by_table_and_rowid_and_status_and_createdat", (q) =>
            before(q.eq("table", table).eq("rowId", rowId).eq("status", status)),
          )
          .order("desc");
      if (origin !== undefined)
        return revisions
          .withIndex("by_table_and_rowid_and_origin_and_createdat", (q) =>
            before(q.eq("table", table).eq("rowId", rowId).eq("origin", origin)),
          )
          .order("desc");
      return revisions
        .withIndex("by_table_and_rowid_and_createdat", (q) =>
          before(q.eq("table", table).eq("rowId", rowId)),
        )
        .order("desc");
    }
    if (table !== undefined) {
      if (status !== undefined && origin !== undefined)
        return revisions
          .withIndex("by_table_and_status_and_origin_and_createdat", (q) =>
            before(q.eq("table", table).eq("status", status).eq("origin", origin)),
          )
          .order("desc");
      if (status !== undefined)
        return revisions
          .withIndex("by_table_and_status_and_createdat", (q) =>
            before(q.eq("table", table).eq("status", status)),
          )
          .order("desc");
      if (origin !== undefined)
        return revisions
          .withIndex("by_table_and_origin_and_createdat", (q) =>
            before(q.eq("table", table).eq("origin", origin)),
          )
          .order("desc");
      return revisions
        .withIndex("by_table_and_createdat", (q) => before(q.eq("table", table)))
        .order("desc");
    }
    if (status !== undefined && origin !== undefined)
      return revisions
        .withIndex("by_status_and_origin_and_createdat", (q) =>
          before(q.eq("status", status).eq("origin", origin)),
        )
        .order("desc");
    if (status !== undefined)
      return revisions
        .withIndex("by_status_and_createdat", (q) => before(q.eq("status", status)))
        .order("desc");
    if (origin !== undefined)
      return revisions
        .withIndex("by_origin_and_createdat", (q) => before(q.eq("origin", origin)))
        .order("desc");
    return revisions.withIndex("by_createdat", (q) => before(q)).order("desc");
  }
}
