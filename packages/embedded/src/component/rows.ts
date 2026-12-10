import { v } from "convex/values";

import { type Units, unitsValidator } from "./pages";
import { Secret } from "./sequenced/secret";
import { Stamp } from "./stamp";
import { query, type QueryCtx } from "./server";
import type { Sealed } from "../../../../docs/spec/sync/pages.yaml";
import type { Departed, Ranked, Scope } from "../../../../docs/spec/sync/peers.yaml";
import type { Hosted, Refused } from "../../../../docs/spec/sync/reset.md";

export const experimental_reuseContext = true;

const keysValidator = () => v.object({ mac: v.bytes(), key: v.bytes(), caps: v.bytes() });

/** {@link Sealed}: the keys a hosted run seals its cursors under; it reads no stamp ({@link Hosted}). */
export const span = query({
  get args() {
    return {};
  },
  get returns() {
    return keysValidator();
  },
  handler: async (ctx) => {
    const keys = await Secret.span(ctx.db);
    if (keys === undefined) throw Stamp.unsealed();
    return keys;
  },
});

/**
 * {@link Sealed}, {@link Refused}, {@link Scope}: the keys a device's page read seals its bounds and
 * capabilities under, refused unless the state is current.
 */
export const page = query({
  get args() {
    return { rows: v.optional(v.array(v.object({ table: v.string(), rowId: v.string() }))) };
  },
  get returns() {
    return v.object({ ...keysValidator().fields, units: v.optional(unitsValidator()) });
  },
  handler: async (ctx, { rows }) => {
    await new Stamp(ctx.db).ensure();
    const keys = await Secret.span(ctx.db);
    if (keys === undefined) throw Stamp.unsealed();
    return rows === undefined || rows.length === 0
      ? keys
      : { ...keys, units: await new RoomUnits(ctx.db).read(rows) };
  },
});

/** {@link Ranked} */
class RoomUnits {
  constructor(private readonly db: QueryCtx["db"]) {}

  /** The fold units of `rows`, each with its marks and its cells' sources, and the plain unit
   * with the row's epoch ({@link Departed}); none for a row no room record rendered. */
  async read(rows: readonly { table: string; rowId: string }[]): Promise<Units> {
    const out = [];
    for (const { table, rowId } of rows) {
      const units = await this.db
        .query("roomUnits")
        .withIndex("by_unit", (q) => q.eq("table", table).eq("rowId", rowId))
        .collect();
      if (units.length === 0) continue;
      out.push({
        table,
        rowId,
        units: units.map(({ unit, marks, sources, cells, epoch }) => ({
          unit,
          marks,
          sources,
          cells,
          ...(epoch === undefined ? {} : { epoch }),
        })),
      });
    }
    return out;
  }
}

/** {@link Ranked} */
export const units = query({
  get args() {
    return { rows: v.array(v.object({ table: v.string(), rowId: v.string() })) };
  },
  get returns() {
    return unitsValidator();
  },
  handler: async (ctx, { rows }) => await new RoomUnits(ctx.db).read(rows),
});
