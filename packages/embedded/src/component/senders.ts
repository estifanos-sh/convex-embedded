import { type Infer, v } from "convex/values";

import { Cells } from "../lib/cells";
import type { Rows } from "../lib/rows";
import type { RoomUnit } from "./room";
import type { Doc, QueryCtx } from "./server";
import type { Audience } from "../../../../docs/spec/fields/sealed.yaml";
import type { Borne, Ordered, Sender, Succeeded } from "../../../../docs/spec/sync/keys.yaml";

/** {@link Audience}; docs/spec/fields/sealed.yaml, Envelope */
export const sealedHandleValidator = () =>
  v.object({
    field: v.string(),
    audience: v.string(),
    table: v.string(),
    handle: v.string(),
  });
export type SealedHandle = Infer<ReturnType<typeof sealedHandleValidator>>;

/** {@link Sender}, {@link Audience} */
export class Senders {
  constructor(private readonly db: QueryCtx["db"]) {}

  /** {@link Audience}, {@link Ordered}, {@link Borne} */
  async hold(units: readonly RoomUnit[], rooted: Rows<true>): Promise<boolean> {
    const seen = new Cells();
    for (const { cells, room, sealed = [] } of units) {
      const written = new Set(cells);
      for (const { field, audience, table, handle } of sealed) {
        if (!written.has(field) && !written.has(audience)) continue;
        if (room === undefined) return false;
        if (seen.has(table, room, handle)) continue;
        seen.add(table, room, handle);
        const records = await this.db
          .query("senders")
          .withIndex("by_sender", (q) => q.gte("sender", handle).lt("sender", `${handle}g`))
          .collect();
        const held =
          records.length === 0 ? rooted.has(table, room) : await this.#names(records, table, room);
        if (!held) return false;
      }
    }
    return true;
  }

  /** {@link Succeeded} */
  async #names(records: readonly Doc<"senders">[], table: string, row: string): Promise<boolean> {
    for (const keyring of new Set(records.map((record) => record.keyring))) {
      const head = await this.db.get("keyrings", keyring);
      if (head?.table !== table || head.row !== row) continue;
      if (head.status.kind === "keyed" || head.status.kind === "succeeded") return true;
    }
    return false;
  }
}
