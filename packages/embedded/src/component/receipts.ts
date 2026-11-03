import { v } from "convex/values";

import { recordCommands } from "../sequence/op";
import {
  admittedValidator,
  effectsValidator,
  enqueuedValidator,
  epochValidator,
  errorValidator,
  stoodValidator,
} from "./sequenced/answers";
import { Capabilities } from "./sequenced/capabilities";
import { envelopeValidator } from "./sequenced/claim";
import { Insertions } from "./sequenced/insertions";
import { Replicas } from "./sequenced/replicas";
import { mutation } from "./server";
import type { Component } from "../../../../docs/engineering/size.yaml";
import type { Admitted } from "../../../../docs/spec/mutations/replay.yaml";
import type { None } from "../../../../docs/spec/fields/merge.yaml";

/** `sequencer.enqueue` for a run that wrote no collaborative field ({@link Admitted}, {@link None}), apart from the merge engine ({@link Component}). */
export const settle = mutation({
  args: {
    writer: v.bytes(),
    identity: v.optional(v.string()),
    record: v.bytes(),
    root: v.string(),
    push: envelopeValidator,
    acked: v.number(),
    effects: v.optional(effectsValidator),
    inserted: v.array(
      v.object({ table: v.string(), id: v.string(), ordinal: v.number(), lineage: v.string() }),
    ),
    stood: stoodValidator,
    epoch: epochValidator,
  },
  returns: enqueuedValidator,
  handler: async (ctx, args) => {
    const replicas = await Replicas.open(ctx, args);
    if (replicas.answer() !== undefined) throw Replicas.unadmitted();
    Replicas.commands(recordCommands(replicas.record));
    await new Insertions(ctx.db).insert(args.inserted, replicas.record.counter, args.root);
    return { ...(await replicas.settle("none", args.effects)), queued: false };
  },
});

/**
 * Settle a record whose handler threw, or that crossed a Convex limit alone: its counter is spent
 * and its receipt answers `outcome` with why, so its replica's later records are admitted in
 * order. Nothing is queued. A record its replica's admission row does not admit is answered from it
 * instead, writing nothing, `admitted` false ({@link Admitted}). A handler that threw read the `B`
 * its read-ahead read on the push's snapshot, whose oldest version it reads again (`stood`), as
 * `enqueue` does.
 */
export const refuse = mutation({
  args: {
    writer: v.bytes(),
    identity: v.optional(v.string()),
    record: v.bytes(),
    /** The root the replica was first minted as, under which its first settle files its writer. */
    root: v.string(),
    push: envelopeValidator,
    acked: v.number(),
    error: errorValidator,
    stood: stoodValidator,
    epoch: epochValidator,
  },
  returns: admittedValidator,
  handler: async (ctx, args) => {
    const replicas = await Replicas.open(ctx, args);
    const answered = replicas.answer();
    if (answered !== undefined)
      return {
        ...Replicas.follow(
          new Capabilities(replicas.secret),
          args.identity,
          replicas.record,
          answered,
          replicas.started,
        ),
        admitted: false,
      };
    const outcome = args.error.code === "EMBEDDED_REJECTED" ? "rejected" : "limitExceeded";
    return { ...(await replicas.settle(outcome, undefined, args.error)), admitted: true };
  },
});

export const experimental_reuseContext = true;
