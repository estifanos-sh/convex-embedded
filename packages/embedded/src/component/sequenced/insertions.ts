import { hostedError } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import type { Writer } from "../../sequence/writer";
import type { MutationCtx } from "../server";
import { Lineage } from "./lineage";
import { Taken } from "./taken";
import type { Filed } from "../../../../../docs/spec/fields/lineage.yaml";
import type { Prefix } from "../../../../../docs/spec/fields/ids.yaml";

const claimRefused = (message: string) => hostedError("EMBEDDED_INVALID_ARGUMENT", message);

interface Claimed {
  readonly table: string;
  readonly rowId: string;
  readonly ordinal: number;
  readonly lineage: string;
}

/** {@link Filed} */
interface Run {
  readonly lo: number;
  hi: number;
  readonly ids: string[];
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
    const runs = new Map<string, { table: string; took: Map<number, string> }>();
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
      const run = runs.get(prefix) ?? { table, took: new Map<number, string>() };
      if (run.took.has(parts.counter)) throw Insertions.#named(parts.counter, prefix);
      run.took.set(parts.counter, id);
      runs.set(prefix, run);
      claims.push({ table, rowId: id, ordinal, lineage });
    }
    for (const [prefix, { table, took }] of runs)
      for (const { lo, hi, ids: run } of Insertions.#runs(took)) {
        const found = await this.block(table, prefix, lo, hi);
        if (found !== null && Lineage.first(found) <= hi)
          throw Insertions.#named(Math.max(lo, Lineage.first(found)), prefix);
        for (let at = 0; at < run.length; at += LIMITS.mintBlock) {
          const block = run.slice(at, at + LIMITS.mintBlock);
          await this.db.insert("mints", {
            table,
            prefix,
            last: lo + at + block.length - 1,
            ids: block,
          });
        }
      }
    for (const { table, rowId, ordinal, lineage } of claims)
      if (filed.has(table))
        await this.db.insert("insertions", { table, rowId, owner, counter, ordinal, lineage });
  }

  /** {@link Filed} */
  static #runs(this: void, took: ReadonlyMap<number, string>): Run[] {
    const runs: Run[] = [];
    for (const [counter, id] of [...took].sort(([a], [b]) => a - b)) {
      const run = runs.at(-1);
      if (run !== undefined && run.hi + 1 === counter) {
        run.hi = counter;
        run.ids.push(id);
      } else runs.push({ lo: counter, hi: counter, ids: [id] });
    }
    return runs;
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
