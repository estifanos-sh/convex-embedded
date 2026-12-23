import { type Infer, v } from "convex/values";

import type { Doc, QueryCtx } from "./server";
import type { Rooted } from "../../../../docs/spec/fields/sealed.yaml";
import type { Priced } from "../../../../docs/spec/sync/pages.yaml";

type Head = Doc<"keyrings">;

/** {@link Rooted} */
export const rootedValidator = () =>
  v.union(v.literal("keyed"), v.literal("keyless"), v.literal("unrooted"));
export type Rootedness = Infer<ReturnType<typeof rootedValidator>>;

/** {@link Rooted}, {@link Priced} */
export class Roots {
  constructor(private readonly db: QueryCtx["db"]) {}

  /** {@link Rooted} */
  async of(audiences: readonly { table: string; row: string }[]): Promise<Rootedness[]> {
    const rooted: Rootedness[] = [];
    for (const { table, row } of audiences) rooted.push(await this.rooted(table, row));
    return rooted;
  }

  /** {@link Rooted} */
  async rooted(table: string, row: string): Promise<Rootedness> {
    let rooted: "keyless" | "unrooted" = "unrooted";
    for (const [low, high] of [
      ["keyed", "keyless"],
      ["staged", "succeeded"],
    ] as const) {
      const head = await this.status(table, row, low, high);
      if (head === null) continue;
      if (head.status.kind !== "keyless") return "keyed";
      rooted = "keyless";
    }
    return rooted;
  }

  async status(
    table: string,
    row: string,
    low: Head["status"]["kind"],
    high = low,
  ): Promise<Head | null> {
    return await this.db
      .query("keyrings")
      .withIndex("by_table_and_row_and_status", (q) =>
        q.eq("table", table).eq("row", row).gte("status.kind", low).lte("status.kind", high),
      )
      .first();
  }
}
