import { hostedError } from "../../lib/error";
import type { Writer } from "../../sequence/writer";
import type { MutationCtx } from "../server";
import { Lineage } from "./lineage";
import { Taken } from "./taken";
import type { Filed } from "../../../../../docs/spec/fields/lineage.yaml";
import type { Prefix } from "../../../../../docs/spec/fields/ids.yaml";

const claimRefused = (message: string) => hostedError("EMBEDDED_INVALID_ARGUMENT", message);

interface Claimed {
  readonly table: string;
  readonly prefix: string;
  readonly counter: number;
  readonly rowId: string;
  readonly ordinal: number;
  readonly lineage: string;
}

/** {@link Filed}; docs/spec/sync/retention.yaml, Lineage */
export class Insertions extends Lineage {
  constructor(protected override readonly db: MutationCtx["db"]) {
    super(db);
  }

  async insert(
    minted: string,
    taken: string,
    filed: ReadonlySet<string>,
    counter: number,
    owner: string,
    writer: Writer,
    identity: string | undefined,
  ): Promise<void> {
    const ids = Taken.decode(taken);
    /** {@link Prefix} */
    const owned = new Map<string, boolean>([[writer.prefix, true]]);
    const claims: Claimed[] = [];
    const runs = new Map<string, { table: string; counters: Set<number> }>();
    for (const [ordinal, lineage] of (minted.length === 0 ? [] : minted.split(",")).entries()) {
      const id = ids[ordinal];
      if (id === undefined || id === null || lineage.length === 0) continue;
      const parts = Insertions.minted(lineage);
      if (parts === undefined)
        throw claimRefused(`A replay's insert claims ${lineage}, no id minted for it.`);
      let owns = owned.get(parts.random);
      if (owns === undefined) {
        owns = await this.#owns(owner, identity, parts.random);
        owned.set(parts.random, owns);
      }
      if (!owns)
        throw claimRefused(`A replay claims an id under ${parts.random}, no prefix of its root.`);
      const { table, prefix } = parts;
      const run = runs.get(prefix) ?? { table, counters: new Set<number>() };
      if (run.counters.has(parts.counter)) throw Insertions.#named(parts.counter, prefix);
      run.counters.add(parts.counter);
      runs.set(prefix, run);
      claims.push({ table, prefix, counter: parts.counter, rowId: id, ordinal, lineage });
    }
    for (const [prefix, { table, counters }] of runs) await this.#unnamed(table, prefix, counters);
    for (const { table, prefix, counter: claimed, rowId, ordinal, lineage } of claims) {
      await this.db.insert("mints", { table, prefix, counter: claimed, rowId });
      if (filed.has(table))
        await this.db.insert("insertions", { table, rowId, owner, counter, ordinal, lineage });
    }
  }

  /** {@link Filed} */
  async #unnamed(table: string, prefix: string, counters: ReadonlySet<number>): Promise<void> {
    const sorted = [...counters].sort((a, b) => a - b);
    for (let at = 0; at < sorted.length;) {
      const lo = sorted[at] ?? 0;
      let hi = lo;
      for (at += 1; sorted[at] === hi + 1; at += 1) hi += 1;
      const row = await this.db
        .query("mints")
        .withIndex("by_table_and_prefix_and_counter", (q) =>
          q.eq("table", table).eq("prefix", prefix).gte("counter", lo).lte("counter", hi),
        )
        .first();
      if (row !== null) throw Insertions.#named(row.counter, prefix);
    }
  }

  static #named(this: void, counter: number, prefix: string) {
    return claimRefused(
      `A replay claims counter ${counter} under ${prefix}, which names another row.`,
    );
  }

  /** {@link Prefix} */
  async #owns(root: string, identity: string | undefined, prefix: string): Promise<boolean> {
    const row = await this.db
      .query("admissions")
      .withIndex("by_root_and_prefix", (q) => q.eq("root", root).eq("prefix", prefix))
      .first();
    return row !== null && row.identity === identity;
  }
}
