import { v } from "convex/values";

import { bytesHash } from "../lib/hash";
import { internal } from "./_generated/api";
import { MAX_CHANGES } from "./bounds";
import { Commit } from "./commit";
import { Fold } from "./fold";
import { Ledger } from "./ledger";
import { Materialize } from "./materialize";
import { Fields } from "./merge/field";
import {
  commitRequestValidator,
  mergeCheckpointManifestValidator,
  pullChangeValidator,
  pullMergeValidator,
  rowInputValidator,
  runtimeValidator,
  settlementValidator,
} from "./model";
import { Pull } from "./pull";
import { Replicas } from "./replica";
import { internalAction, internalMutation, internalQuery, mutation, query } from "./server";
import { Witness } from "./witness";

const effectWireValidator = v.object({
  effectId: v.string(),
  cursor: v.string(),
  bytes: v.bytes(),
  hash: v.string(),
});
const fieldRequest = {
  table: v.string(),
  rowId: v.string(),
  field: v.string(),
  epoch: v.number(),
  cursor: v.union(v.string(), v.null()),
};
const foldArgs = { fieldId: v.id("fields"), epoch: v.number() };

export const commit = mutation({
  args: { request: commitRequestValidator },
  returns: settlementValidator,
  handler: (ctx, args) => new Commit(ctx).apply(args.request),
});

export const pull = query({
  args: { runtime: runtimeValidator, rows: v.array(rowInputValidator) },
  returns: v.object({
    members: v.array(v.object({ table: v.string(), rowId: v.string() })),
    changes: v.array(pullChangeValidator),
    merge: v.array(pullMergeValidator),
  }),
  handler: (ctx, args) => new Pull(ctx).read(args.runtime, args.rows),
});

export const causalRead = query({
  args: fieldRequest,
  returns: v.union(
    v.object({ kind: v.literal("stale") }),
    v.object({
      effects: v.array(effectWireValidator),
      continueCursor: v.union(v.string(), v.null()),
      isDone: v.boolean(),
    }),
  ),
  handler: (ctx, args) => new Pull(ctx).causal(args),
});

export const checkpointRead = query({
  args: { ...fieldRequest, checkpointId: v.id("checkpoints") },
  returns: v.union(
    v.object({ kind: v.literal("stale") }),
    v.object({
      checkpoint: mergeCheckpointManifestValidator,
      chunks: v.array(v.object({ ordinal: v.number(), bytes: v.bytes(), hash: v.string() })),
      effects: v.array(effectWireValidator),
      continueCursor: v.union(v.string(), v.null()),
      isDone: v.boolean(),
    }),
  ),
  handler: (ctx, args) => new Pull(ctx).checkpoint(args),
});

export const materialize = query({
  args: {
    rows: v.array(v.object({ table: v.string(), rowId: v.string(), fields: v.array(v.string()) })),
  },
  returns: v.array(v.object({ table: v.string(), rowId: v.string(), values: v.any() })),
  handler: (ctx, args) => new Materialize(ctx).read(args.rows),
});

export const progress = mutation({
  args: { replicaId: v.string(), consumedSeq: v.int64(), identity: v.optional(v.string()) },
  returns: v.null(),
  handler: async (ctx, args) => {
    await new Replicas(ctx).progress(args.identity, args.replicaId, undefined, args.consumedSeq);
    return null;
  },
});

export const witnessRead = query({
  args: { rows: v.array(v.object({ table: v.string(), rowId: v.string() })) },
  returns: v.array(
    v.object({
      table: v.string(),
      rowId: v.string(),
      merge: v.array(
        v.object({ field: v.string(), epoch: v.number(), cursor: v.optional(v.string()) }),
      ),
    }),
  ),
  handler: (ctx, args) => new Witness(ctx).read(args.rows),
});

/**
 * Detach the collaborative fields of rows a hosted mutation deleted outside a replay.
 *
 * A replayed commit detaches as part of `commit`; a mutation invoked on the deployment directly
 * has no commit, so the app wrapper reports its deletions here. Detaching is the same either way:
 * the history stays for the revisions that reference it until the app removes it.
 */
export const detach = mutation({
  args: { rows: v.array(v.object({ table: v.string(), rowId: v.string() })) },
  returns: v.null(),
  handler: async (ctx, args) => {
    if (args.rows.length > MAX_CHANGES) {
      throw new Error(`Embedded detach accepts at most ${MAX_CHANGES} rows.`);
    }
    await new Fields(ctx).detach(args.rows.map((row) => ({ op: "del" as const, ...row })));
    return null;
  },
});

export const fold = internalAction({
  args: foldArgs,
  returns: v.null(),
  handler: async (ctx, args) => {
    const folded = await ctx.runQuery(internal.protocol.foldRead, args);
    if (folded === null) return null;
    await ctx.runMutation(internal.protocol.foldWrite, {
      ...args,
      throughCursor: folded.through,
      supersedes: folded.supersedes,
      hash: await bytesHash(folded.bytes),
      chunks: await Fold.chunks(folded.bytes),
      clock: folded.clock,
    });
    return null;
  },
});

export const foldRead = internalQuery({
  args: foldArgs,
  returns: v.union(
    v.null(),
    v.object({
      bytes: v.bytes(),
      clock: v.bytes(),
      through: v.int64(),
      supersedes: v.union(v.id("checkpoints"), v.null()),
    }),
  ),
  handler: (ctx, args) => new Fold(ctx).read(args.fieldId, args.epoch),
});

export const foldWrite = internalMutation({
  args: {
    ...foldArgs,
    throughCursor: v.int64(),
    supersedes: v.union(v.id("checkpoints"), v.null()),
    hash: v.string(),
    chunks: v.array(v.object({ bytes: v.bytes(), hash: v.string() })),
    clock: v.bytes(),
  },
  returns: v.null(),
  handler: async (ctx, args) => {
    await new Fold(ctx).write(args);
    return null;
  },
});

/**
 * Retire expired replay envelopes. Off the push path: a sweep reads the whole expired range, and
 * a push that swept would conflict with every other push retiring the same rows.
 */
export const replaySweep = internalMutation({
  args: {},
  returns: v.null(),
  handler: async (ctx) => {
    await new Ledger(ctx).sweep();
    return null;
  },
});
