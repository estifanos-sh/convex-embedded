import type { QueryCtx } from "./server";
import type { Members } from "../../../../docs/spec/sync/peers.yaml";

/** {@link Members} */
export class Changes {
  constructor(private readonly ctx: QueryCtx) {}

  async highest(principal: string): Promise<bigint> {
    const row = await this.ctx.db
      .query("directory")
      .withIndex("by_changed", (q) => q.eq("principal", principal))
      .order("desc")
      .first();
    const gone = await this.ctx.db
      .query("directoryGone")
      .withIndex("by_changed", (q) => q.eq("principal", principal))
      .order("desc")
      .first();
    const [listed, removed] = [row?.changed ?? 0n, gone?.changed ?? 0n];
    return listed > removed ? listed : removed;
  }

  async since(principal: string, after: bigint | undefined) {
    const past = after ?? 0n;
    const rows = await this.ctx.db
      .query("directory")
      .withIndex("by_changed", (q) => q.eq("principal", principal).gt("changed", past))
      .collect();
    const gone =
      after === undefined
        ? []
        : await this.ctx.db
            .query("directoryGone")
            .withIndex("by_changed", (q) => q.eq("principal", principal).gt("changed", past))
            .collect();
    return { rows, gone, through: await this.highest(principal) };
  }
}
