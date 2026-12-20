import { v } from "convex/values";

import { Ancestry } from "./sequenced/ancestry";
import { Replicas } from "./sequenced/replicas";
import { Writer } from "../sequence/writer";
import { query } from "./server";
import type { Diverged } from "../../../../docs/spec/sync/drift.yaml";

export const experimental_reuseContext = true;

// docs/engineering/size.yaml, Deployment
/** {@link Diverged} */
export const below = query({
  get args() {
    return { writer: v.bytes(), through: v.number() };
  },
  get returns() {
    return v.boolean();
  },
  handler: async (ctx, { writer, through }) => {
    const { hex } = new Writer(new Uint8Array(writer));
    return !(await Ancestry.filed(ctx.db, hex)) || (await Replicas.below(ctx.db, hex, through));
  },
});
