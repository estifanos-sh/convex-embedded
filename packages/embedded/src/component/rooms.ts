import { v } from "convex/values";

import { Room } from "./room";
import { query } from "./server";
import type { Ranked } from "../../../../docs/spec/sync/peers.yaml";

export const experimental_reuseContext = true;

/** {@link Ranked}: the fold units of `rows` an answer carries with them, each with its marks and its
 * cells' sources, the plain unit with the row's epoch where an arrival moved it in; none for a row
 * no room record rendered. */
export const units = query({
  get args() {
    return { rows: v.array(v.object({ table: v.string(), rowId: v.string() })) };
  },
  get returns() {
    return v.array(
      v.object({
        table: v.string(),
        rowId: v.string(),
        units: v.array(
          v.object({
            unit: v.string(),
            marks: v.bytes(),
            sources: v.bytes(),
            cells: v.array(v.object({ cell: v.string(), source: v.number() })),
            epoch: v.optional(v.bytes()),
          }),
        ),
      }),
    );
  },
  handler: async (ctx, { rows }) => await Room.units(ctx.db, rows),
});
