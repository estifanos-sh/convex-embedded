import { v } from "convex/values";

import { admittedValidator, epochValidator, errorValidator } from "./sequenced/answers";
import { envelopeValidator } from "./sequenced/claim";
import { Replicas } from "./sequenced/replicas";
import { Bytes } from "./sequenced/bytes";
import { Writer } from "../sequence/id";
import { mutation, query } from "./server";
import type { Resend } from "../../../../docs/spec/mutations/admission.yaml";
import type { Admitted } from "../../../../docs/spec/mutations/replay.yaml";

/** {@link Resend} */
export const through = query({
  args: { writer: v.bytes() },
  returns: v.number(),
  handler: async (ctx, { writer }) =>
    (await Replicas.row(ctx.db, new Writer(Bytes.of(writer)).hex))?.readyThrough ?? -1,
});

/** {@link Admitted} */
export const refuse = mutation({
  args: {
    writer: v.bytes(),
    identity: v.optional(v.string()),
    root: v.string(),
    envelope: envelopeValidator,
    clock: v.number(),
    minted: v.number(),
    rows: v.array(v.bytes()),
    acked: v.number(),
    error: errorValidator,
    epoch: epochValidator,
  },
  returns: admittedValidator,
  handler: async (ctx, args) => {
    const replicas = await Replicas.open(ctx, args);
    const answered = replicas.answer();
    if (answered !== undefined) return { ...answered, admitted: false };
    const outcome = args.error.code === "EMBEDDED_REJECTED" ? "rejected" : "limitExceeded";
    return { ...(await replicas.settle(outcome, undefined, args.error)), admitted: true };
  },
});

export const experimental_reuseContext = true;
