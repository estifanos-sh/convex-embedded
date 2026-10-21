/**
 * The shells' gates. Optimistic: one optimistic update over `n` and `10n` watched queries, then the
 * answer of one other query, counts the results the client reads for it (one: the query the update
 * touches), as Convex's client reads only what an update asks. Turns: one remote turn over `n`
 * and `10n` attached tabs of which one waits on it counts the frames posted for it (one: the
 * waiting tab's, docs/laws/tabs.md). Each is one `gate` line, as `run.ts --race scale` reads it.
 */
import { makeFunctionReference } from "convex/server";

import { Awaiting } from "../../src/worker/awaiting";
import { Leader } from "../../src/worker/leader";
import type { RunnerState } from "../../src/worker/leader";
import { Worker } from "../../src/worker/runtime";
import type { WorkerResponse } from "../../src/worker/protocol";
import { Queries, QueryWatch } from "../../src/runtime/queries";

export class ShellCost {
  static async optimistic(watches: number): Promise<number> {
    const publishers: Array<(value: unknown, error: unknown) => void> = [];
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
    for (const publish of publishers) publish([], undefined);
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
      publishers[watches - 1]?.(["landed"], undefined);
    } finally {
      Object.defineProperty(QueryWatch.prototype, "settled", settled);
    }
    return reads;
  }

  static async turn(tabs: number): Promise<number> {
    const runtime: Worker = Object.create(Worker.prototype);
    Object.assign(runtime, {
      runner: { route: () => Promise.resolve({ execution: "blocked" }) },
    });
    const leader = new Leader(
      runtime,
      { fence: "f", leaderId: "l" },
      { identity: Object.create(null), storagePath: "p" },
      () => undefined,
    );
    let posts = 0;
    const runners = Array.from({ length: tabs }, (_, index) =>
      ShellCost.runner(`t${index}`, () => (posts += 1)),
    );
    for (const runner of runners) leader.runners.set(runner.id, runner);
    const [waiting] = runners;
    if (waiting === undefined) return 0;
    const route = (id: number) =>
      leader.handle(waiting, { args: ["q", {}, "query"], id, op: "call", path: "route" });
    await route(1);
    runtime.page?.frame({ turned: true });
    await route(2);
    posts = 0;
    runtime.page?.frame({ turned: true });
    return posts;
  }

  private static runner(id: string, post: (response: WorkerResponse) => void): RunnerState {
    return {
      activeMutations: 0,
      awaiting: new Awaiting(),
      gone: new AbortController(),
      confirm: () => undefined,
      id,
      installs: new Map(),
      observed: false,
      pending: new Set(),
      post,
      remoteConfigured: false,
      watches: new Map(),
    };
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
      [
        "S2",
        "turn posts",
        "frames posted a turn, one tab waiting",
        10,
        await ShellCost.turn(10),
        await ShellCost.turn(100),
        1,
      ],
    ] as const;
    const lines = gates.map(([item, name, unit, n, at, atM, most]) => {
      const pass = at <= most && atM <= most;
      return `gate ${JSON.stringify({ item, gate: `${name} (TS)`, unit, n, m: 10 * n, at, atM, bound: `<= ${most}`, pass })}`;
    });
    return { lines, flat: lines.every((line) => line.includes('"pass":true')) };
  }
}
