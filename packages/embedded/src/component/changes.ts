import type { Doc } from "./_generated/dataModel";
import type { QueryCtx } from "./server";
import { LIMITS } from "../lib/limits";
import { DocumentSize } from "../lib/size";
import type { Usage } from "../lib/limit";
import { Meter } from "./meter";
import { Peeked } from "./peeked";
import type { Members } from "../../../../docs/spec/sync/peers.yaml";

/** {@link Members} */
export type Paged = {
  rows: Doc<"directory">[];
  gone: Doc<"directoryGone">[];
  through: bigint;
  done: boolean;
};

/** {@link Members} */
export class Changes {
  constructor(private readonly ctx: QueryCtx) {}

  async highest(principal: string): Promise<bigint> {
    const row = await this.#newest("directory", principal);
    const gone = await this.#newest("directoryGone", principal);
    const [listed, removed] = [row?.changed ?? 0n, gone?.changed ?? 0n];
    return listed > removed ? listed : removed;
  }

  /** {@link Members} */
  async since(principal: string, after: bigint | undefined, room: number): Promise<Paged> {
    const past = after ?? 0n;
    const meter = new Meter(this.ctx);
    const rows = new Peeked(
      this.ctx.db
        .query("directory")
        .withIndex("by_changed", (q) => q.eq("principal", principal).gt("changed", past))
        [Symbol.asyncIterator](),
    );
    const gone =
      after === undefined
        ? undefined
        : new Peeked(
            this.ctx.db
              .query("directoryGone")
              .withIndex("by_changed", (q) => q.eq("principal", principal).gt("changed", past))
              [Symbol.asyncIterator](),
          );
    const kept: Paged = { rows: [], gone: [], through: past, done: false };
    let [bytes, most]: [number, Partial<Usage>] = [DocumentSize.value([]), {}];
    for (;;) {
      const metrics = await meter.metrics();
      if (Meter.short(metrics, Meter.times(most, 2)) !== undefined) return kept;
      const [listed, tomb] = [await rows.peek(), await gone?.peek()];
      most = Meter.most(most, Meter.usage(metrics), await meter.used());
      const row = listed !== undefined && (tomb === undefined || listed.changed < tomb.changed);
      const next = row ? listed : tomb;
      if (next === undefined) break;
      const size =
        DocumentSize.value([row ? Changes.listed(listed) : next.key]) - DocumentSize.value([]);
      if (kept.rows.length + kept.gone.length === LIMITS.arrayItems || bytes + size > room)
        return kept;
      bytes += size;
      if (row) kept.rows.push(listed);
      else if (tomb !== undefined) kept.gone.push(tomb);
      kept.through = next.changed;
      (row ? rows : gone)?.take();
    }
    if (after === undefined) {
      const tip = (await this.#newest("directoryGone", principal))?.changed ?? 0n;
      if (tip > kept.through) kept.through = tip;
    }
    return { ...kept, done: true };
  }

  /** {@link Members} */
  static listed(this: void, { key, index, relay }: Doc<"directory">) {
    return relay === undefined ? { key, index } : { key, index, relay };
  }

  async #newest(table: "directory" | "directoryGone", principal: string) {
    return await this.ctx.db
      .query(table)
      .withIndex("by_changed", (q) => q.eq("principal", principal))
      .order("desc")
      .first();
  }
}
