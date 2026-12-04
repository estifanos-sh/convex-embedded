import { v } from "convex/values";

import { Ancestry } from "./sequenced/ancestry";
import { Replicas } from "./sequenced/replicas";
import { Bytes } from "./sequenced/bytes";
import { Writer } from "../sequence/id";
import { query } from "./server";
import type { Diverged } from "../../../../docs/spec/sync/drift.yaml";

export const experimental_reuseContext = true;

/** {@link Diverged}: whether `writer`'s admission stands below `through`, or no first admitted
 * push of it stands. */
export const below = query({
  get args() {
    return { writer: v.bytes(), through: v.number() };
  },
  get returns() {
    return v.boolean();
  },
  handler: async (ctx, { writer, through }) => {
    const { hex } = new Writer(Bytes.of(writer));
    return !(await Ancestry.filed(ctx.db, hex)) || (await Replicas.below(ctx.db, hex, through));
  },
});
