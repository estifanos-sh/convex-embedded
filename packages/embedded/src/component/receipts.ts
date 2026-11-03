import { v } from "convex/values";

import { recordCommands } from "../sequence/op";
import {
  effectsValidator,
  enqueuedValidator,
  epochValidator,
  stoodValidator,
} from "./sequenced/answers";
import { envelopeValidator } from "./sequenced/claim";
import { Insertions } from "./sequenced/insertions";
import { Replicas } from "./sequenced/replicas";
import { Secret } from "./sequenced/secret";
import { Tops } from "./sequenced/tops";
import { Stamp } from "./stamp";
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
    await Stamp.pushed(ctx.db, args.epoch);
    await Stamp.admit(ctx);
    await Tops.stood(ctx.db, args.stood);
    const replicas = await Replicas.open(ctx.db, Secret.open(ctx.db), args);
    if (replicas.answer() !== undefined) throw Replicas.unadmitted();
    Replicas.commands(recordCommands(replicas.record));
    await new Insertions(ctx.db).insert(args.inserted, replicas.record.counter, args.root);
    return { ...(await replicas.settle("none", args.effects)), queued: false };
  },
});

export const experimental_reuseContext = true;
