import { v } from "convex/values";

import { Replicas } from "./sequenced/replicas";
import { Bytes } from "./sequenced/bytes";
import { Writer } from "../sequence/id";
import { query } from "./server";
import type { Resend } from "../../../../docs/spec/mutations/admission.yaml";

export const experimental_reuseContext = true;

/** {@link Resend}: `0`, below every counter, for a writer no replica row holds. */
export const through = query({
  get args() {
    return { writer: v.bytes() };
  },
  get returns() {
    return v.number();
  },
  handler: async (ctx, { writer }) =>
    (await Replicas.row(ctx.db, new Writer(Bytes.of(writer)).hex))?.readyThrough ?? 0,
});
