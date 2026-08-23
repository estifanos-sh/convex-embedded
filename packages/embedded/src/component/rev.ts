import { paginationOptsValidator } from "convex/server";
import type {
  DataModelFromSchemaDefinition,
  GenericMutationCtx,
  GenericQueryCtx,
  MutationBuilder,
  QueryBuilder,
} from "convex/server";
import {
  internalMutationGeneric,
  internalQueryGeneric,
  mutationGeneric,
  queryGeneric,
} from "convex/server";
import { v } from "convex/values";
import { paginator } from "convex-helpers/server/pagination";

import { crdtKindValidator, deleteResult, deleteResultValidator, revisionKey } from "./model";
import schema from "./schema";
import { read as readTime } from "./time";
import { bytesHash, hashValue } from "../hash";

type DataModel = DataModelFromSchemaDefinition<typeof schema>;
type QueryCtx = GenericQueryCtx<DataModel>;
type MutationCtx = GenericMutationCtx<DataModel>;
const query = queryGeneric as QueryBuilder<DataModel, "public">;
const mutation = mutationGeneric as MutationBuilder<DataModel, "public">;
const internalQuery = internalQueryGeneric as QueryBuilder<DataModel, "internal">;
const internalMutation = internalMutationGeneric as MutationBuilder<DataModel, "internal">;
const MAX_CRDT_FIELDS = 64;
const MAX_DELETE = 1024;
const MAX_LINEAGE = 256;

const origin = v.union(
  v.literal("savepoint"),
  v.literal("conflict"),
  v.literal("rejected"),
  v.literal("displaced"),
  v.literal("delete"),
);
const status = v.union(v.literal("active"), v.literal("retained"));
const snapshot = v.object({
  field: v.string(),
  kind: crdtKindValidator,
  bytes: v.bytes(),
  hash: v.string(),
});
const revisionValidator = v.object({
  revId: v.string(),
  groupId: v.string(),
  table: v.string(),
  rowId: v.string(),
  origin,
  status,
  parentRevId: v.optional(v.string()),
  createdAt: v.number(),
  deleted: v.boolean(),
  value: v.optional(v.any()),
  crdt: v.array(v.object({ field: v.string(), kind: crdtKindValidator, hash: v.string() })),
});

export const create = mutation({
  args: { table: v.string(), rowId: v.string(), value: v.optional(v.any()), deleted: v.boolean() },
  returns: revisionValidator,
  handler: (ctx, args) => insert(ctx, { ...args, origin: "savepoint", retryIdempotent: true }),
});
export const createReplay = mutation({
  args: {
    table: v.string(),
    rowId: v.string(),
    value: v.optional(v.any()),
    deleted: v.boolean(),
    replay: v.object({ mutationId: v.string(), ordinal: v.number(), createdAt: v.number() }),
    captureId: v.optional(v.string()),
    snapshots: v.optional(v.array(snapshot)),
  },
  returns: revisionValidator,
  handler: (ctx, args) => insert(ctx, { ...args, origin: "savepoint" }),
});
export const createLocal = internalMutation({
  args: {
    table: v.string(),
    rowId: v.string(),
    value: v.optional(v.any()),
    deleted: v.boolean(),
    snapshots: v.array(snapshot),
  },
  returns: revisionValidator,
  handler: (ctx, args) => insert(ctx, { ...args, origin: "savepoint" }),
});
export const retain = mutation({
  args: {
    table: v.string(),
    rowId: v.string(),
    value: v.optional(v.any()),
    deleted: v.boolean(),
    origin: v.union(
      v.literal("conflict"),
      v.literal("rejected"),
      v.literal("displaced"),
      v.literal("delete"),
    ),
    captureId: v.optional(v.string()),
  },
  returns: revisionValidator,
  handler: (ctx, args) => insert(ctx, args),
});
export const retainLocal = internalMutation({
  args: {
    table: v.string(),
    rowId: v.string(),
    value: v.optional(v.any()),
    deleted: v.boolean(),
    origin: v.union(
      v.literal("conflict"),
      v.literal("rejected"),
      v.literal("displaced"),
      v.literal("delete"),
    ),
    snapshots: v.array(snapshot),
  },
  returns: revisionValidator,
  handler: (ctx, args) => insert(ctx, args),
});

export const checkpointWrite = mutation({
  args: {
    captureId: v.string(),
    table: v.string(),
    rowId: v.string(),
    snapshots: v.array(snapshot),
  },
  returns: v.null(),
  handler: async (ctx, args) => {
    for (const value of args.snapshots) {
      await assertSnapshot(value);
      const blobId = await inlineBlob(ctx, value.bytes, value.hash);
      const prior = await ctx.db
        .query("revisionStaging")
        .withIndex("by_captureid", (q) => q.eq("captureId", args.captureId))
        .take(MAX_CRDT_FIELDS + 1);
      const duplicate = prior.find((entry) => entry.field === value.field);
      if (
        duplicate &&
        (duplicate.table !== args.table ||
          duplicate.rowId !== args.rowId ||
          duplicate.kind !== value.kind ||
          duplicate.blobId !== blobId)
      )
        throw new Error("Revision capture field changed.");
      if (!duplicate)
        await ctx.db.insert("revisionStaging", {
          captureId: args.captureId,
          table: args.table,
          rowId: args.rowId,
          field: value.field,
          kind: value.kind,
          blobId,
          createdAt: readTime(),
        });
    }
    return null;
  },
});

export const restoreRead = internalQuery({
  args: { table: v.string(), rowId: v.string(), revId: v.string() },
  returns: v.array(snapshot),
  handler: async (ctx, args) => {
    const row = await rowRead(ctx, args.table, args.rowId, args.revId);
    if (!row) throw new Error("Revision not found.");
    const links = await ctx.db
      .query("revisionCrdt")
      .withIndex("by_revid", (q) => q.eq("revId", row.revId))
      .take(MAX_CRDT_FIELDS + 1);
    if (links.length > MAX_CRDT_FIELDS) throw new Error("Revision has too many CRDT fields.");
    return await Promise.all(
      links.map(async (link) => {
        if (link.blobId) {
          const bytes = await blobBytes(ctx, link.blobId);
          return { field: link.field, kind: link.kind, bytes, hash: await bytesHash(bytes) };
        }
        if (!link.checkpointId) throw new Error("Revision CRDT link is incomplete.");
        const checkpoint = await ctx.db.get("crdtCheckpoints", link.checkpointId);
        if (!checkpoint?.blobId || checkpoint.state !== "ready")
          throw new Error("Revision CRDT checkpoint is unavailable.");
        const bytes = await blobBytes(ctx, checkpoint.blobId);
        return { field: link.field, kind: link.kind, bytes, hash: await bytesHash(bytes) };
      }),
    );
  },
});

export const get = query({
  args: { table: v.string(), rowId: v.string(), revId: v.string() },
  returns: v.union(revisionValidator, v.null()),
  handler: async (ctx, args) => {
    const row = await rowRead(ctx, args.table, args.rowId, args.revId);
    return row ? value(ctx, row) : null;
  },
});
export const list = query({
  args: {
    where: v.optional(
      v.object({
        table: v.optional(v.string()),
        rowId: v.optional(v.string()),
        origin: v.optional(origin),
        status: v.optional(status),
        createdBefore: v.optional(v.number()),
      }),
    ),
    paginationOpts: paginationOptsValidator,
  },
  returns: v.object({
    page: v.array(revisionValidator),
    isDone: v.boolean(),
    continueCursor: v.string(),
  }),
  handler: async (ctx, args) => {
    const where = args.where ?? {};
    const stream = revisionListStream(ctx, where);
    const page = await stream.paginate(args.paginationOpts);
    return {
      page: await Promise.all(page.page.map((row) => value(ctx, row))),
      isDone: page.isDone,
      continueCursor: page.continueCursor,
    };
  },
});

type RevisionWhere = {
  table?: string;
  rowId?: string;
  origin?: "savepoint" | "conflict" | "rejected" | "displaced" | "delete";
  status?: "active" | "retained";
  createdBefore?: number;
};

function revisionListStream(ctx: QueryCtx, where: RevisionWhere) {
  const revisions = paginator(ctx.db, schema).query("revisions");
  const before = where.createdBefore;
  if (where.table !== undefined && where.rowId !== undefined) {
    if (where.status !== undefined && where.origin !== undefined)
      return revisions
        .withIndex("by_table_rowid_status_origin_createdat", (q) => {
          const range = q
            .eq("table", where.table!)
            .eq("rowId", where.rowId!)
            .eq("status", where.status!)
            .eq("origin", where.origin!);
          return before === undefined ? range : range.lt("createdAt", before);
        })
        .order("desc");
    if (where.status !== undefined)
      return revisions
        .withIndex("by_table_and_rowid_and_status_and_createdat", (q) => {
          const range = q
            .eq("table", where.table!)
            .eq("rowId", where.rowId!)
            .eq("status", where.status!);
          return before === undefined ? range : range.lt("createdAt", before);
        })
        .order("desc");
    if (where.origin !== undefined)
      return revisions
        .withIndex("by_table_and_rowid_and_origin_and_createdat", (q) => {
          const range = q
            .eq("table", where.table!)
            .eq("rowId", where.rowId!)
            .eq("origin", where.origin!);
          return before === undefined ? range : range.lt("createdAt", before);
        })
        .order("desc");
    return revisions
      .withIndex("by_table_and_rowid_and_createdat", (q) => {
        const range = q.eq("table", where.table!).eq("rowId", where.rowId!);
        return before === undefined ? range : range.lt("createdAt", before);
      })
      .order("desc");
  }
  if (where.table !== undefined) {
    if (where.status !== undefined && where.origin !== undefined)
      return revisions
        .withIndex("by_table_and_status_and_origin_and_createdat", (q) => {
          const range = q
            .eq("table", where.table!)
            .eq("status", where.status!)
            .eq("origin", where.origin!);
          return before === undefined ? range : range.lt("createdAt", before);
        })
        .order("desc");
    if (where.status !== undefined)
      return revisions
        .withIndex("by_table_and_status_and_createdat", (q) => {
          const range = q.eq("table", where.table!).eq("status", where.status!);
          return before === undefined ? range : range.lt("createdAt", before);
        })
        .order("desc");
    if (where.origin !== undefined)
      return revisions
        .withIndex("by_table_and_origin_and_createdat", (q) => {
          const range = q.eq("table", where.table!).eq("origin", where.origin!);
          return before === undefined ? range : range.lt("createdAt", before);
        })
        .order("desc");
    return revisions
      .withIndex("by_table_and_createdat", (q) => {
        const range = q.eq("table", where.table!);
        return before === undefined ? range : range.lt("createdAt", before);
      })
      .order("desc");
  }
  if (where.status !== undefined && where.origin !== undefined)
    return revisions
      .withIndex("by_status_and_origin_and_createdat", (q) => {
        const range = q.eq("status", where.status!).eq("origin", where.origin!);
        return before === undefined ? range : range.lt("createdAt", before);
      })
      .order("desc");
  if (where.status !== undefined)
    return revisions
      .withIndex("by_status_and_createdat", (q) => {
        const range = q.eq("status", where.status!);
        return before === undefined ? range : range.lt("createdAt", before);
      })
      .order("desc");
  if (where.origin !== undefined)
    return revisions
      .withIndex("by_origin_and_createdat", (q) => {
        const range = q.eq("origin", where.origin!);
        return before === undefined ? range : range.lt("createdAt", before);
      })
      .order("desc");
  return revisions
    .withIndex("by_createdat", (q) => (before === undefined ? q : q.lt("createdAt", before)))
    .order("desc");
}

export const restore = mutation({
  args: { table: v.string(), rowId: v.string(), revId: v.string() },
  returns: revisionValidator,
  handler: async (ctx, args) => {
    const target = await rowRead(ctx, args.table, args.rowId, args.revId);
    if (!target) throw new Error("Revision not found.");
    if (target.status === "active") return value(ctx, target);
    const links = await ctx.db
      .query("revisionCrdt")
      .withIndex("by_revid", (q) => q.eq("revId", target.revId))
      .take(MAX_CRDT_FIELDS + 1);
    for (const link of links) {
      const bytes = link.blobId
        ? await blobBytes(ctx, link.blobId)
        : link.checkpointId
          ? await checkpointBytes(ctx, link.checkpointId)
          : undefined;
      if (!bytes) throw new Error("Revision CRDT state is unavailable.");
      const hash = await bytesHash(bytes);
      let field = await fieldRead(ctx, args.table, args.rowId, link.field);
      const existing = field !== undefined;
      if (!field) {
        const id = await ctx.db.insert("crdtFields", {
          key: JSON.stringify([args.table, args.rowId, link.field]),
          table: args.table,
          rowId: args.rowId,
          field: link.field,
          kind: link.kind,
          epoch: 0,
          detached: false,
          createdAt: readTime(),
          updatedAt: readTime(),
        });
        field = await ctx.db.get("crdtFields", id);
      } else
        await ctx.db.patch("crdtFields", field._id, {
          epoch: field.epoch + 1,
          detached: false,
          updatedAt: readTime(),
        });
      if (!field) throw new Error("CRDT revision field is unavailable.");
      const epoch = field.epoch + (existing ? 1 : 0);
      const blobId = await inlineBlob(ctx, bytes, hash);
      await ctx.db.insert("crdtCheckpoints", {
        fieldId: field._id,
        epoch,
        state: "ready",
        blobId,
        createdAt: readTime(),
        updatedAt: readTime(),
      });
    }
    const active = await ctx.db
      .query("revisions")
      .withIndex("by_table_and_rowid_and_status", (q) =>
        q.eq("table", args.table).eq("rowId", args.rowId).eq("status", "active"),
      )
      .take(2);
    if (active.length > 1 && active.some((row) => row._id !== target._id))
      throw new Error("Revision active state is inconsistent.");
    let prior: (typeof active)[number] | undefined;
    for (const row of active)
      if (row._id !== target._id) {
        await ctx.db.patch("revisions", row._id, { status: "retained" });
        prior = row;
      }
    // Only a walk that proves the prior lineage misses this revision may record the new edge; an
    // exhausted walk keeps the revision's own parent, which cannot close a cycle.
    const parentRevId =
      prior && (await revisionLineage(ctx, prior.parentRevId, target.revId)) === "unreached"
        ? prior.revId
        : target.parentRevId;
    await ctx.db.patch("revisions", target._id, { status: "active", parentRevId });
    return value(ctx, { ...target, status: "active", parentRevId });
  },
});

export const remove = mutation({
  args: { table: v.string(), rowId: v.string(), revId: v.string(), numItems: v.number() },
  returns: deleteResultValidator,
  handler: async (ctx, args) => {
    const row = await ctx.db
      .query("revisions")
      .withIndex("by_revid", (q) => q.eq("revId", args.revId))
      .unique();
    if (row && (row.table !== args.table || row.rowId !== args.rowId)) return deleteResult(0, true);
    if (row?.status === "active") throw new Error("The active revision cannot be removed.");
    // A CRDT link is only reachable through its revision, so the revision goes before the first
    // byte is released: a later page can never strand a readable revision on freed bytes. The links
    // outlive it as the removal's own resume handle, and a retry drains them without it.
    let removed = 0;
    if (row) {
      await ctx.db.delete("revisions", row._id);
      removed = 1;
    }
    const limit = Math.min(MAX_DELETE, Math.max(1, args.numItems));
    let deleted = 0;
    while (deleted < limit) {
      const [link] = await ctx.db
        .query("revisionCrdt")
        .withIndex("by_revid", (q) => q.eq("revId", args.revId))
        .take(1);
      if (!link) return deleteResult(removed + deleted, true);
      const result = await removeRevisionLink(ctx, link, limit - deleted);
      deleted += result.deleted;
      if (!result.isDone) return deleteResult(removed + deleted, false);
    }
    const [remaining] = await ctx.db
      .query("revisionCrdt")
      .withIndex("by_revid", (q) => q.eq("revId", args.revId))
      .take(1);
    return deleteResult(removed + deleted, remaining === undefined);
  },
});

async function removeRevisionLink(
  ctx: MutationCtx,
  link: DataModel["revisionCrdt"]["document"],
  limit: number,
): Promise<{ deleted: number; isDone: boolean }> {
  if (!link.blobId) {
    await ctx.db.delete("revisionCrdt", link._id);
    return deleteResult(1, true);
  }
  const [checkpoints, staging, revisions] = await Promise.all([
    ctx.db
      .query("crdtCheckpoints")
      .withIndex("by_blobid", (q) => q.eq("blobId", link.blobId!))
      .take(1),
    ctx.db
      .query("revisionStaging")
      .withIndex("by_blobid", (q) => q.eq("blobId", link.blobId!))
      .take(1),
    ctx.db
      .query("revisionCrdt")
      .withIndex("by_blobid", (q) => q.eq("blobId", link.blobId!))
      .take(2),
  ]);
  if (checkpoints[0] || staging[0] || revisions.some((reference) => reference._id !== link._id)) {
    await ctx.db.delete("revisionCrdt", link._id);
    return deleteResult(1, true);
  }
  // The blob row goes before its first chunk so a paged removal never commits a readable blob whose
  // bytes it has already released.
  const blob = await ctx.db.get(link.blobId);
  if (blob) await ctx.db.delete("blobs", blob._id);
  const chunks = await ctx.db
    .query("blobChunks")
    .withIndex("by_blobid_and_ordinal", (q) => q.eq("blobId", link.blobId!))
    .take(limit + 1);
  const page = chunks.slice(0, limit);
  for (const chunk of page) await ctx.db.delete("blobChunks", chunk._id);
  if (chunks.length > page.length) return deleteResult(page.length + (blob ? 1 : 0), false);
  await ctx.db.delete("revisionCrdt", link._id);
  return deleteResult(page.length + (blob ? 2 : 1), true);
}

async function insert(
  ctx: MutationCtx,
  args: {
    table: string;
    rowId: string;
    value?: unknown;
    deleted: boolean;
    origin: "savepoint" | "conflict" | "rejected" | "displaced" | "delete";
    replay?: { mutationId: string; ordinal: number; createdAt: number };
    captureId?: string;
    retryIdempotent?: boolean;
    snapshots?: Array<{
      field: string;
      kind: "text" | "count" | "loro" | "set";
      bytes: ArrayBuffer;
      hash: string;
    }>;
  },
) {
  const staged =
    args.captureId === undefined
      ? undefined
      : await ctx.db
          .query("revisionStaging")
          .withIndex("by_captureid", (q) => q.eq("captureId", args.captureId!))
          .take(MAX_CRDT_FIELDS + 1);
  if (staged && staged.length > MAX_CRDT_FIELDS)
    throw new Error("Revision has too many CRDT fields.");
  const snapshots = staged
    ? await Promise.all(
        staged.map(async (entry) => ({
          field: entry.field,
          kind: entry.kind,
          bytes: await blobBytes(ctx, entry.blobId),
          hash: await blobHash(ctx, entry.blobId),
        })),
      )
    : (args.snapshots ?? (await liveSnapshots(ctx, args.table, args.rowId)));
  if (snapshots.length > MAX_CRDT_FIELDS) throw new Error("Revision has too many CRDT fields.");
  for (const item of snapshots) await assertSnapshot(item);
  const fingerprint = await hashValue({
    deleted: args.deleted,
    value: args.deleted ? null : args.value,
    crdt: snapshots.map(({ field, kind, hash }) => ({ field, kind, hash })),
  });
  if (args.retryIdempotent) {
    const existing = await ctx.db
      .query("revisions")
      .withIndex("by_table_and_rowid_and_fingerprint", (q) =>
        q.eq("table", args.table).eq("rowId", args.rowId).eq("fingerprint", fingerprint),
      )
      .unique();
    if (existing) return value(ctx, existing);
  }
  const revId = crypto.randomUUID();
  const createdAt = args.replay?.createdAt ?? readTime();
  await ctx.db.insert("revisions", {
    key: revisionKey(createdAt, revId),
    revId,
    groupId: crypto.randomUUID(),
    table: args.table,
    rowId: args.rowId,
    origin: args.origin,
    status: "retained",
    ...(args.value === undefined ? {} : { value: args.value }),
    deleted: args.deleted,
    fingerprint,
    createdAt,
  });
  for (const item of snapshots) {
    const blobId = await inlineBlob(ctx, item.bytes, item.hash);
    await ctx.db.insert("revisionCrdt", { revId, field: item.field, kind: item.kind, blobId });
  }
  for (const entry of staged ?? []) await ctx.db.delete("revisionStaging", entry._id);
  const row = await rowRead(ctx, args.table, args.rowId, revId);
  if (!row) throw new Error("Created revision was not readable.");
  return value(ctx, row);
}

async function liveSnapshots(ctx: MutationCtx, table: string, rowId: string) {
  const fields = await ctx.db
    .query("crdtFields")
    .withIndex("by_table_and_rowid_and_field", (q) => q.eq("table", table).eq("rowId", rowId))
    .take(MAX_CRDT_FIELDS + 1);
  if (fields.length > MAX_CRDT_FIELDS) throw new Error("Revision has too many CRDT fields.");
  return await Promise.all(
    fields
      .filter((field) => !field.detached)
      .map(async (field) => {
        const [checkpoint] = await ctx.db
          .query("crdtCheckpoints")
          .withIndex("by_field_epoch_state_cursor", (q) =>
            q.eq("fieldId", field._id).eq("epoch", field.epoch).eq("state", "ready"),
          )
          .order("desc")
          .take(1);
        if (!checkpoint?.blobId)
          throw new Error(`Revision requires an explicit checkpoint for ${table}.${field.field}.`);
        const bytes = await blobBytes(ctx, checkpoint.blobId);
        return { field: field.field, kind: field.kind, bytes, hash: await bytesHash(bytes) };
      }),
  );
}
async function value(ctx: QueryCtx, row: any) {
  const crdt = await ctx.db
    .query("revisionCrdt")
    .withIndex("by_revid", (q) => q.eq("revId", row.revId))
    .take(MAX_CRDT_FIELDS + 1);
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
    crdt: await Promise.all(
      crdt.map(async (link) => ({
        field: link.field,
        kind: link.kind,
        hash: link.blobId
          ? await blobHash(ctx, link.blobId)
          : await checkpointHash(ctx, link.checkpointId),
      })),
    ),
  };
}
/**
 * Walks the retained lineage from `parentRevId`, stopping at `targetRevId`, a repeat, or
 * `MAX_LINEAGE` ancestors. A walk that runs out of budget answers `"unknown"` rather than scanning a
 * chain long enough to exceed the transaction's document limit.
 */
async function revisionLineage(
  ctx: QueryCtx | MutationCtx,
  parentRevId: string | undefined,
  targetRevId: string,
): Promise<"reaches" | "unreached" | "unknown"> {
  const seen = new Set<string>();
  let cursor = parentRevId;
  while (cursor !== undefined && !seen.has(cursor)) {
    if (cursor === targetRevId) return "reaches";
    if (seen.size >= MAX_LINEAGE) return "unknown";
    seen.add(cursor);
    const row = await ctx.db
      .query("revisions")
      .withIndex("by_revid", (q) => q.eq("revId", cursor!))
      .unique();
    cursor = row?.parentRevId;
  }
  return "unreached";
}

async function rowRead(ctx: QueryCtx | MutationCtx, table: string, rowId: string, revId: string) {
  const row = await ctx.db
    .query("revisions")
    .withIndex("by_revid", (q) => q.eq("revId", revId))
    .unique();
  return row?.table === table && row.rowId === rowId ? row : null;
}
async function fieldRead(ctx: QueryCtx | MutationCtx, table: string, rowId: string, field: string) {
  return await ctx.db
    .query("crdtFields")
    .withIndex("by_table_and_rowid_and_field", (q) =>
      q.eq("table", table).eq("rowId", rowId).eq("field", field),
    )
    .unique();
}
async function assertSnapshot(item: { bytes: ArrayBuffer; hash: string }) {
  if ((await bytesHash(item.bytes)) !== item.hash)
    throw new Error("CRDT revision snapshot hash does not match its bytes.");
}
async function inlineBlob(ctx: MutationCtx, bytes: ArrayBuffer, hash: string) {
  const existing = await ctx.db
    .query("blobs")
    .withIndex("by_hash", (q) => q.eq("hash", hash))
    .unique();
  if (existing) {
    if (existing.state !== "ready") throw new Error("Revision blob is unavailable.");
    return existing._id;
  }
  const now = readTime();
  const blobId = await ctx.db.insert("blobs", {
    hash,
    bytes: bytes.byteLength,
    chunks: 1,
    state: "ready",
    createdAt: now,
    updatedAt: now,
  });
  await ctx.db.insert("blobChunks", { blobId, ordinal: 0, bytes, hash });
  return blobId;
}
async function blobBytes(ctx: QueryCtx | MutationCtx, blobId: any): Promise<ArrayBuffer> {
  const blob = await ctx.db.get("blobs", blobId);
  if (!blob || blob.state !== "ready") throw new Error("Revision checkpoint blob is unavailable.");
  const chunks = await ctx.db
    .query("blobChunks")
    .withIndex("by_blobid_and_ordinal", (q) => q.eq("blobId", blobId))
    .take(blob.chunks + 1);
  const out = new Uint8Array(blob.bytes);
  let offset = 0;
  for (const chunk of chunks) {
    out.set(new Uint8Array(chunk.bytes), offset);
    offset += chunk.bytes.byteLength;
  }
  if (chunks.length !== blob.chunks || (await bytesHash(out.buffer)) !== blob.hash)
    throw new Error("Revision checkpoint blob is corrupt.");
  return out.buffer;
}
async function checkpointBytes(ctx: MutationCtx, checkpointId: any) {
  const checkpoint = await ctx.db.get("crdtCheckpoints", checkpointId);
  if (!checkpoint?.blobId || checkpoint.state !== "ready") return undefined;
  return blobBytes(ctx, checkpoint.blobId);
}
async function checkpointHash(ctx: QueryCtx, checkpointId: any) {
  const checkpoint = checkpointId ? await ctx.db.get("crdtCheckpoints", checkpointId) : null;
  if (!checkpoint?.blobId) throw new Error("Revision checkpoint is unavailable.");
  const blob = await ctx.db.get("blobs", checkpoint.blobId);
  if (!blob) throw new Error("Revision checkpoint blob is unavailable.");
  return blob.hash;
}
async function blobHash(ctx: QueryCtx, blobId: any) {
  const blob = await ctx.db.get("blobs", blobId);
  if (!blob || blob.state !== "ready") throw new Error("Revision blob is unavailable.");
  return blob.hash;
}
