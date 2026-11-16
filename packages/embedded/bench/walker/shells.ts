/**
 * The shells' gate. Optimistic: one optimistic update over `n` and `10n` watched queries, then the
 * answer of one other query, counts the results the client reads for it (one: the query the update
 * touches), as Convex's client reads only what an update asks. It is one `gate` line, as
 * `run.ts --race scale` reads it.
 */
import { makeFunctionReference } from "convex/server";

import { Queries } from "../../src/client/queries";
import { QueryWatch } from "../../src/client/query-watch";
import type { Transition } from "../../src/lib/transition";

export class ShellCost {
  static async optimistic(watches: number): Promise<number> {
    const publishers: Array<
      (value: unknown, error: unknown, transition: Transition | undefined) => void
    > = [];
    const queries = new Queries({
      subscribe: (_watch, _query, _args, publish) => {
        publishers.push(publish);
        return Promise.resolve(() => undefined);
      },
    });
    const refs = Array.from({ length: watches }, (_, index) =>
      makeFunctionReference<"query">(`q:q${index}`),
    );
    for (const ref of refs) queries.listen(ref, {}, () => undefined);
    for (const publish of publishers) publish([], undefined, undefined);
    const [first] = refs;
    if (first === undefined) return 0;
    queries.apply((store) => {
      const held = store.getQuery(first, {});
      store.setQuery(first, {}, [...(held ?? []), "optimistic"]);
    }, {});
    const settled = Reflect.getOwnPropertyDescriptor(QueryWatch.prototype, "settled");
    const get = settled?.get;
    if (settled === undefined || get === undefined) return 0;
    let reads = 0;
    Object.defineProperty(QueryWatch.prototype, "settled", {
      ...settled,
      get(this: QueryWatch) {
        reads += 1;
        return get.call(this);
      },
    });
    try {
      publishers[watches - 1]?.(["landed"], undefined, undefined);
    } finally {
      Object.defineProperty(QueryWatch.prototype, "settled", settled);
    }
    return reads;
  }

  static async lines(): Promise<{ lines: string[]; flat: boolean }> {
    const gates = [
      [
        "S1",
        "optimistic reads",
        "results read an answer",
        200,
        await ShellCost.optimistic(200),
        await ShellCost.optimistic(2_000),
        2,
      ],
    ] as const;
    const lines = gates.map(([item, name, unit, n, at, atM, most]) => {
      const pass = at <= most && atM <= most;
      return `gate ${JSON.stringify({ item, gate: `${name} (TS)`, unit, n, m: 10 * n, at, atM, bound: `<= ${most}`, pass })}`;
    });
    return { lines, flat: lines.every((line) => line.includes('"pass":true')) };
  }
}
