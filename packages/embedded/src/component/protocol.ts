import { v } from "convex/values";

import { Commit } from "./commit";
import { Writer } from "./merge/writer";
import { Ledger } from "./ledger";
import { Materialize } from "./materialize";
import { Copies } from "./copies";
import { Fields } from "./merge/field";
import { Images } from "./merge/images";
import {
  editRequestValidator,
  previewRequestValidator,
  editedValidator,
  writeRequestValidator,
  writtenValidator,
  locateRequestValidator,
  locatedValidator,
  cutRequestValidator,
  cutValidator,
  scalarsRequestValidator,
  writerRequestValidator,
  writerValidator,
  collectedValidator,
  effectWireValidator,
  imageCursorValidator,
  mergeCheckpointManifestValidator,
  copyRequestValidator,
  mirrorRequestValidator,
  mirroredValidator,
  retentionReasonValidator,
  sweptValidator,
} from "./model";
import { Pull } from "./pull";
import { Retention } from "./retention";
import { Uploads, bindRequestValidator, reserveRequestValidator } from "./uploads";
import { internalMutation, mutation, query } from "./server";

const fieldRequest = {
  table: v.string(),
  rowId: v.string(),
  field: v.string(),
};
const effectPage = {
  effects: v.array(effectWireValidator),
  continueCursor: v.union(v.int64(), v.null()),
  isDone: v.boolean(),
};

export const writer = query({
  args: writerRequestValidator.fields,
  returns: writerValidator,
  handler: (ctx, args) => new Writer(ctx).scope(args),
});

export const locate = query({
  args: locateRequestValidator.fields,
  returns: v.union(locatedValidator, v.null()),
  handler: (ctx, { container, index, ...at }) => new Writer(ctx).locate(at, container, index),
});

export const cut = query({
  args: cutRequestValidator.fields,
  returns: cutValidator,
  handler: (ctx, { update, shape, ...at }) => new Writer(ctx).cut(at, update, shape),
});

export const scalars = query({
  args: scalarsRequestValidator.fields,
  returns: v.array(v.union(v.bytes(), v.null())),
  handler: (ctx, { update, indexes, ...at }) => new Writer(ctx).scalars(at, update, indexes),
});

/** Each row's lineage id, which names it inside collaborative values. */
export const lineages = query({
  args: { rows: v.array(v.object({ table: v.string(), id: v.string() })) },
  returns: v.array(v.string()),
  handler: (ctx, { rows }) => new Fields(ctx).lineageOf(rows),
});

/** The hosted id each lineage id names, or `null` for one no replay has inserted yet. */
export const hosted = query({
  args: { rows: v.array(v.object({ table: v.string(), lineage: v.string() })) },
  returns: v.array(v.union(v.string(), v.null())),
  handler: (ctx, { rows }) => new Fields(ctx).hostedOf(rows),
});

export const preview = query({
  args: previewRequestValidator.fields,
  returns: v.any(),
  handler: (ctx, { source, ...at }) => new Writer(ctx).preview(at, source),
});

export const edit = mutation({
  args: editRequestValidator.fields,
  returns: editedValidator,
  handler: (ctx, args) => new Commit(ctx).edit(args),
});

export const write = mutation({
  args: writeRequestValidator.fields,
  returns: writtenValidator,
  handler: (ctx, args) => new Commit(ctx).write(args),
});

export const hold = internalMutation({
  args: {
    fieldId: v.id("fields"),
    reason: retentionReasonValidator,
    checkpointId: v.id("checkpoints").optional(),
    ttlMs: v.number(),
  },
  returns: v.id("holds"),
  handler: (ctx, args) => new Retention(ctx).hold(args),
});

export const release = internalMutation({
  args: { holdId: v.id("holds") },
  returns: v.null(),
  handler: async (ctx, args) => {
    await new Retention(ctx).release(args.holdId);
    return null;
  },
});

export const collect = internalMutation({
  args: { fieldId: v.id("fields"), limit: v.number() },
  returns: collectedValidator,
  handler: (ctx, args) => new Retention(ctx).collect(args.fieldId, args.limit),
});

export const schedule = internalMutation({
  args: { fieldId: v.id("fields"), limit: v.number() },
  returns: v.null(),
  handler: async (ctx, args) => {
    await new Retention(ctx).schedule(args.fieldId, args.limit);
    return null;
  },
});

export const collectPass = internalMutation({
  args: { fieldId: v.id("fields") },
  returns: v.null(),
  handler: async (ctx, args) => {
    await new Retention(ctx).pass(args.fieldId);
    return null;
  },
});

export const orphans = internalMutation({
  args: { cursor: v.union(v.string(), v.null()), limit: v.number() },
  returns: sweptValidator,
  handler: (ctx, args) => new Retention(ctx).orphans(args.cursor, args.limit),
});

export const sweepPass = internalMutation({
  args: {},
  returns: v.null(),
  handler: async (ctx) => {
    await new Retention(ctx).sweepPass();
    return null;
  },
});

/**
 * One page of each named field's log past its cursor, the fields read together in one query;
 * `limit` bounds the effects each page returns, a share of the read's budget.
 */
export const causalReads = query({
  args: {
    reads: v.array(v.object({ ...fieldRequest, cursor: v.union(v.int64(), v.null()) })),
    limit: v.number(),
  },
  returns: v.array(
    v.union(
      v.object({
        kind: v.literal("stale"),
        checkpoint: mergeCheckpointManifestValidator.optional(),
      }),
      v.object({ ...effectPage, checkpoint: mergeCheckpointManifestValidator.optional() }),
    ),
  ),
  handler: (ctx, { reads, limit }) => {
    const pull = new Pull(ctx);
    return Promise.all(reads.map((read) => pull.causal({ ...read, limit })));
  },
});

/**
 * A page of each named field's state image and the tail past its cut, the fields read together in
 * one query; `chunks` and `limit` bound each page's chunks and effects, a share of the read's
 * budget.
 */
export const checkpointReads = query({
  args: {
    reads: v.array(
      v.object({ ...fieldRequest, checkpointId: v.id("blobs"), cursor: imageCursorValidator }),
    ),
    chunks: v.number(),
    limit: v.number(),
  },
  returns: v.array(
    v.union(
      v.object({
        kind: v.literal("stale"),
        checkpoint: mergeCheckpointManifestValidator.optional(),
      }),
      v.object({
        checkpoint: mergeCheckpointManifestValidator,
        chunks: v.array(v.object({ ordinal: v.number(), bytes: v.bytes(), hash: v.bytes() })),
        effects: v.array(effectWireValidator),
        continueCursor: imageCursorValidator,
        isDone: v.boolean(),
      }),
    ),
  ),
  handler: (ctx, { reads, chunks, limit }) => {
    const pull = new Pull(ctx);
    return Promise.all(reads.map((read) => pull.checkpoint({ ...read, chunks, limit })));
  },
});

export const materialize = query({
  args: {
    rows: v.array(
      v.object({
        table: v.string(),
        rowId: v.string(),
        fields: v.array(v.string()),
        shapes: v.optional(v.any()),
      }),
    ),
  },
  returns: v.array(v.object({ table: v.string(), rowId: v.string(), values: v.any() })),
  handler: (ctx, args) => new Materialize(ctx).read(args.rows),
});

/** What hosted reads read of replicated rows: each row's copy, one point read a row. */
export const mirror = query({
  args: { rows: v.array(mirrorRequestValidator) },
  returns: v.array(mirroredValidator),
  handler: (ctx, args) => new Copies(ctx).read(args.rows),
});

/** Rewrites the copies hosted reads read of rows a mutation no device ran edited or inserted. */
export const copy = mutation({
  args: { rows: v.array(copyRequestValidator) },
  returns: v.array(mirroredValidator),
  handler: (ctx, args) => new Copies(ctx).write(args.rows),
});

export const progress = mutation({
  args: { replicaId: v.string(), consumedSeq: v.int64(), identity: v.string().optional() },
  returns: v.null(),
  handler: async (ctx, args) => {
    await new Ledger(ctx).progress(args.identity, args.replicaId, undefined, args.consumedSeq);
    return null;
  },
});

/** Reserve a replica's upload of one file: the file already bound to it, or `null` to upload. */
export const reserve = mutation({
  args: { request: reserveRequestValidator },
  returns: v.union(v.string(), v.null()),
  handler: (ctx, args) => new Uploads(ctx).reserve(args.request),
});

/** Bind the file an upload URL stored to its reservation, answering the file bound. */
export const bind = mutation({
  args: { request: bindRequestValidator },
  returns: v.string(),
  handler: (ctx, args) => new Uploads(ctx).bind(args.request),
});

/** Forget the upload a file deleted through an embedded mutation was bound to. */
export const forget = mutation({
  args: { storageId: v.string() },
  returns: v.null(),
  handler: async (ctx, args) => {
    await new Uploads(ctx).forget(args.storageId);
    return null;
  },
});

/**
 * Detach the fields of rows a hosted mutation deleted outside a replay: it has no commit to
 * detach through, so the app wrapper reports its deletions here.
 */
export const detach = mutation({
  args: { rows: v.array(v.object({ table: v.string(), rowId: v.string() })) },
  returns: v.null(),
  handler: async (ctx, args) => {
    await new Fields(ctx).detach(args.rows);
    return null;
  },
});

/** One bounded step of a field's state image build, which schedules the next. */
export const image = internalMutation({
  args: { fieldId: v.id("fields") },
  returns: v.null(),
  handler: async (ctx, args) => {
    await new Images(ctx).step(args.fieldId);
    return null;
  },
});

// Convex keeps this module's evaluated context for the next call it serves (convex-backend
// `AnalyzedModule::reuse_context`), so a call evaluates no module; the component keeps no module
// state, so nothing leaks between calls.
export const experimental_reuseContext = true;
