import { hostedError } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import type { Doc, MutationCtx } from "../server";
import { Lineage } from "./lineage";
import { type Skip, Skips } from "./skips";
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

/** {@link Filed}, {@link Prefix} */
export type Inserted =
  | { readonly kind: "filed"; readonly through: number | undefined }
  | { readonly kind: "refused"; readonly error: ReturnType<typeof claimRefused> };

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
    identity: string | undefined,
    own: { readonly prefix: string | undefined; readonly minted: Skip | undefined },
  ): Promise<Inserted> {
    let through: number | undefined;
    const risen = new Map<string, number>();
    const ids = Taken.decode(taken);
    /** {@link Prefix} */
    const owned = new Map<string, Doc<"admissions"> | null>();
    const claims: Claimed[] = [];
    const runs = new Map<string, { table: string; random: string; took: Map<number, string> }>();
    for (const [ordinal, lineage] of (minted.length === 0 ? [] : minted.split(",")).entries()) {
      const id = ids[ordinal];
      if (id === undefined || id === null || lineage.length === 0) continue;
      const parts = Insertions.minted(lineage);
      if (parts === undefined)
        return Insertions.#refused(`A replay's insert claims ${lineage}, no id minted for it.`);
      let owns = owned.get(parts.random);
      if (owns === undefined && parts.random !== own.prefix) {
        owns = await this.#owns(owner, identity, parts.random);
        owned.set(parts.random, owns);
      }
      if (owns === null)
        return Insertions.#refused(
          `A replay claims an id under ${parts.random}, no prefix of its root.`,
        );
      const { table, prefix, random } = parts;
      const run = runs.get(prefix) ?? { table, random, took: new Map<number, string>() };
      if (run.took.has(parts.counter)) return Insertions.#named(parts.counter, prefix);
      run.took.set(parts.counter, id);
      runs.set(prefix, run);
      claims.push({ table, rowId: id, ordinal, lineage });
    }
    for (const [prefix, { table, random, took }] of runs)
      for (const { lo, hi, ids: run } of Insertions.#runs(took)) {
        const mine = random === own.prefix;
        const found =
          mine && own.minted !== undefined && !Skips.covers(own.minted, lo)
            ? null
            : await this.block(table, prefix, lo, hi);
        if (found !== null && Lineage.first(found) <= hi)
          return Insertions.#named(Math.max(lo, Lineage.first(found)), prefix);
        for (let at = 0; at < run.length; at += LIMITS.mintBlock) {
          const block = run.slice(at, at + LIMITS.mintBlock);
          await this.db.insert("mints", {
            table,
            prefix,
            last: lo + at + block.length - 1,
            ids: block,
          });
        }
        if (mine) through = Math.max(through ?? hi, hi);
        else risen.set(random, Math.max(risen.get(random) ?? hi, hi));
      }
    const marks = new Skips(this.db);
    for (const [random, counter] of risen) {
      const row = owned.get(random);
      if (row !== undefined && row !== null) await marks.raise(row, "minted", counter);
    }
    for (const { table, rowId, ordinal, lineage } of claims)
      if (filed.has(table))
        await this.db.insert("insertions", { table, rowId, owner, counter, ordinal, lineage });
    return { kind: "filed", through };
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

  static #refused(this: void, message: string): Inserted {
    return { kind: "refused", error: claimRefused(message) };
  }

  static #named(this: void, counter: number, prefix: string): Inserted {
    return Insertions.#refused(
      `A replay claims counter ${counter} under ${prefix}, which names another row.`,
    );
  }

  /** {@link Prefix} */
  async #owns(
    root: string,
    identity: string | undefined,
    prefix: string,
  ): Promise<Doc<"admissions"> | null> {
    const row = await this.db
      .query("admissions")
      .withIndex("by_prefix_and_root", (q) => q.eq("prefix", prefix).eq("root", root))
      .first();
    return row !== null && row.identity === identity ? row : null;
  }
}
