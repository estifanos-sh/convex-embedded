import { v } from "convex/values";

import { admittedValidator, epochValidator, errorValidator } from "./sequenced/answers";
import { envelopeValidator } from "./sequenced/claim";
import { Replicas } from "./sequenced/replicas";
import { mutation } from "./server";
import type { Admitted } from "../../../../docs/spec/mutations/replay.yaml";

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
