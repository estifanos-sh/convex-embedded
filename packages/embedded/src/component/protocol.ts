import { v } from "convex/values";

import { hostedError } from "../lib/error";
import { internal } from "./_generated/api";
import { Blobs } from "./blob";
import { Commit } from "./commit";
import { Writer } from "./merge/writer";
import { Ledger } from "./ledger";
import { Materialize } from "./materialize";
import { Fields } from "./merge/field";
import {
  arenaValidator,
  editRequestValidator,
  previewRequestValidator,
  editedValidator,
  locateRequestValidator,
  locatedValidator,
  cutRequestValidator,
  cutValidator,
  writerRequestValidator,
  writerValidator,
  changeValidator,
  collectedValidator,
  commitRequestValidator,
  effectWireValidator,
  mergeCheckpointManifestValidator,
  pullMergeValidator,
  retentionReasonValidator,
  rowInputValidator,
  runtimeValidator,
  settlementValidator,
  sweptValidator,
} from "./model";
import { Pull } from "./pull";
import { Retention } from "./retention";
import { internalAction, internalMutation, internalQuery, mutation, query } from "./server";
import { MAX_ROWS } from "./bounds";

const fieldRequest = {
  table: v.string(),
  rowId: v.string(),
  field: v.string(),
  epoch: v.number(),
  cursor: v.union(v.string(), v.null()),
};
const effectPage = {
  effects: v.array(effectWireValidator),
  continueCursor: v.union(v.string(), v.null()),
  isDone: v.boolean(),
};
const foldArgs = { fieldId: v.id("fields"), epoch: v.number() };
const arenaFold = v.union(
  v.object({
    root: v.object({
      build: v.string(),
      groups: v.string(),
      values: v.string().optional(),
      causal: v.string(),
      count: v.number(),
    }),
    pages: v.array(
      v.object({
        tree: v.union(
          v.literal("groups"),
          v.literal("values"),
          v.literal("order"),
          v.literal("root"),
        ),
        position: v.string(),
        bytes: v.bytes(),
        id: v.id("arenaPages").optional(),
      }),
    ),
    removed: v.array(v.id("arenaPages")),
  }),
  v.object({ finding: v.string() }),
  v.object({ absent: v.literal(true) }),
);
const stood = v.union(arenaValidator, v.null());

export const commit = mutation({
  args: { request: commitRequestValidator },
  returns: settlementValidator,
  handler: (ctx, args) => new Commit(ctx).apply(args.request),
});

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
  handler: (ctx, { update, indexes, shape, ...at }) =>
    new Writer(ctx).cut(at, update, indexes, shape),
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

export const hold = internalMutation({
  args: {
    fieldId: v.id("fields"),
    epoch: v.number(),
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

export const pull = query({
  args: { runtime: runtimeValidator, rows: v.array(rowInputValidator) },
  returns: v.object({
    members: v.array(v.object({ table: v.string(), rowId: v.string() })),
    changes: v.array(changeValidator),
    merge: v.array(pullMergeValidator),
  }),
  handler: (ctx, args) => new Pull(ctx).read(args.runtime, args.rows),
});

export const causalRead = query({
  args: fieldRequest,
  returns: v.union(v.object({ kind: v.literal("stale") }), v.object(effectPage)),
  handler: (ctx, args) => new Pull(ctx).causal(args),
});

export const checkpointRead = query({
  args: { ...fieldRequest, checkpointId: v.union(v.id("checkpoints"), v.id("blobs")) },
  returns: v.union(
    v.object({ kind: v.literal("stale") }),
    v.object({
      checkpoint: mergeCheckpointManifestValidator,
      chunks: v.array(v.object({ ordinal: v.number(), bytes: v.bytes(), hash: v.string() })),
      ...effectPage,
    }),
  ),
  handler: (ctx, args) => new Pull(ctx).checkpoint(args),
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

export const progress = mutation({
  args: { replicaId: v.string(), consumedSeq: v.int64(), identity: v.string().optional() },
  returns: v.null(),
  handler: async (ctx, args) => {
    await new Ledger(ctx).progress(args.identity, args.replicaId, undefined, args.consumedSeq);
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
    if (args.rows.length > MAX_ROWS) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `Embedded detach accepts at most ${MAX_ROWS} rows.`,
      );
    }
    await new Fields(ctx).detach(args.rows);
    return null;
  },
});

/** One slice of a field's tail folded; the action reschedules itself while the tail runs past it. */
export const fold = internalAction({
  args: foldArgs,
  returns: v.null(),
  handler: async (ctx, args) => {
    const folded = await ctx.runQuery(internal.protocol.foldRead, args);
    if (folded === null) return null;
    const written = await ctx.runMutation(internal.protocol.foldWrite, {
      ...args,
      throughCursor: folded.through,
      supersedes: folded.supersedes,
      from: folded.base?.from ?? 0,
      ...(await Blobs.append(folded.base?.from ?? 0, folded.base?.state, folded.rest)),
      clock: folded.clock,
      arena: folded.arena,
      stood: folded.stood,
    });
    if (written && folded.more) await ctx.scheduler.runAfter(0, internal.protocol.fold, args);
    return null;
  },
});

export const foldRead = internalQuery({
  args: foldArgs,
  returns: v.union(
    v.null(),
    v.object({
      arena: arenaFold,
      stood,
      base: v.union(
        v.null(),
        v.object({ blobId: v.id("blobs"), from: v.number(), state: v.bytes() }),
      ),
      rest: v.bytes(),
      clock: v.bytes(),
      through: v.int64(),
      supersedes: v.union(v.id("checkpoints"), v.null()),
      more: v.boolean(),
    }),
  ),
  handler: (ctx, args) => new Fields(ctx).foldRead(args.fieldId, args.epoch),
});

export const foldWrite = internalMutation({
  args: {
    ...foldArgs,
    throughCursor: v.int64(),
    supersedes: v.union(v.id("checkpoints"), v.null()),
    from: v.number(),
    chunks: v.array(v.object({ bytes: v.bytes(), hash: v.string() })),
    hash: v.string(),
    state: v.bytes(),
    clock: v.bytes(),
    arena: arenaFold,
    stood,
  },
  returns: v.boolean(),
  handler: (ctx, args) => new Fields(ctx).foldWrite(args),
});

/** Write a field's state image at its current checkpoint, when one is due. */
export const image = internalMutation({
  args: { fieldId: v.id("fields") },
  returns: v.null(),
  handler: async (ctx, args) => {
    await new Fields(ctx).image(args.fieldId);
    return null;
  },
});

/** One bounded step of a field's arena rebuild, rescheduled by the step until it publishes. */
export const arenaBuild = internalMutation({
  args: { fieldId: v.id("fields") },
  returns: v.null(),
  handler: async (ctx, args) => {
    await new Fields(ctx).build(args.fieldId);
    return null;
  },
});

/** Retire expired replay envelopes off the push path, where a sweep would conflict with every push. */
export const replaySweep = internalMutation({
  args: { pass: v.optional(v.literal(true)) },
  returns: v.null(),
  handler: async (ctx, args) => {
    await new Ledger(ctx).sweep(args.pass === true);
    return null;
  },
});
