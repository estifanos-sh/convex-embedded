import { v } from "convex/values";

import {
  admittedValidator,
  answerValidator,
  epochValidator,
  errorValidator,
  heldAnswerValidator,
} from "./sequenced/answers";
import { envelopeValidator } from "./sequenced/claim";
import { Admissions } from "./sequenced/admissions";
import { Replicas } from "./sequenced/replicas";
import { Bytes } from "./sequenced/bytes";
import { Writer } from "../sequence/id";
import { Pass } from "./pass";
import { Collect, droppedValidator } from "./sequenced/collect";
import { mutation, query } from "./server";
import type { Asked, Resend } from "../../../../docs/spec/mutations/admission.yaml";
import type { Admitted } from "../../../../docs/spec/mutations/replay.yaml";
import type { Collected } from "../../../../docs/spec/fields/log.yaml";
import type { Room } from "../../../../docs/spec/runtime/limits/transactions.yaml";

/** {@link Resend} */
export const through = query({
  args: { writer: v.bytes() },
  returns: v.number(),
  handler: async (ctx, { writer }) =>
    (await Replicas.row(ctx.db, new Writer(Bytes.of(writer)).hex))?.readyThrough ?? -1,
});

/** {@link Asked} */
export const asked = mutation({
  args: {
    replicaId: v.string(),
    identity: v.optional(v.string()),
    root: v.string(),
    epoch: epochValidator,
    records: v.array(v.object({ counter: v.number(), seed: v.string() })),
  },
  returns: v.array(answerValidator),
  handler: async (ctx, args) => await Replicas.asked(ctx, args),
});

/** {@link Admitted}, {@link Collected}, {@link Room} */
export const refuse = mutation({
  args: {
    writer: v.bytes(),
    identity: v.optional(v.string()),
    root: v.string(),
    envelope: envelopeValidator,
    clock: v.number(),
    minted: v.number(),
    chain: v.optional(v.bytes()),
    rows: v.array(v.bytes()),
    acked: v.number(),
    error: errorValidator,
    epoch: epochValidator,
    gone: v.array(droppedValidator),
    held: v.optional(v.array(heldAnswerValidator)),
  },
  returns: admittedValidator,
  handler: async (ctx, { gone, held, ...args }) => {
    for (const work of gone) await new Collect(ctx.db).start(new Pass(ctx), work);
    const admissions = new Admissions(ctx);
    const replicas = await admissions.next(args);
    const answered = replicas.answer();
    if (answered !== undefined) return { ...answered, admitted: false };
    const outcome = args.error.code === "EMBEDDED_REJECTED" ? "rejected" : "limitExceeded";
    const settled = await replicas.settle(outcome, undefined, args.error, [], held);
    await admissions.close();
    return { ...settled, admitted: true };
  },
});
