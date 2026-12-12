/**
 * The shells' gates. Optimistic: one optimistic update over `n` and `10n` watched queries, then the
 * answer of one other query, counts the results the client reads for it (one: the query the update
 * touches), as Convex's client reads only what an update asks. Device: `n` and `10n` mutations the
 * device runs, each with an optimistic update, through the client over a runner whose turns land
 * a watch's answer and the call's settlement in one transition, every tenth refused: each misses
 * where the watch does not show the update once the call returns to the caller, where a listener
 * hears a result that is neither the update nor the run's answer, or where the update still shows
 * once the call is answered (docs/spec/mutations/optimistic.yaml, Plain). Device over a port: the
 * same calls from a page's client through a worker port to a leader whose runner lands them, each
 * turn reaching the page as one message. Each is one `gate` line, as `run.ts --race scale` reads it.
 */
import { makeFunctionReference } from "convex/server";

import { EmbeddedClient, type EmbeddedRunner } from "../../src/client/client";
import { Queries } from "../../src/client/queries";
import { QueryWatch } from "../../src/client/query-watch";
import type { RunMutationOptions } from "../../src/client/runner";
import { Trace } from "../../src/client/trace";
import type { OnUpdateCallback } from "../../src/client/watch";
import { EmbeddedInvalidArgumentError } from "../../src/lib/error";
import { Signal } from "../../src/lib/signal";
import { Transition } from "../../src/lib/transition";
import { Leader, type RunnerState } from "../../src/worker/leader";
import { type Link, PortRunner } from "../../src/worker/port";
import type { WorkerRequest, WorkerResponse } from "../../src/worker/protocol";
import { Worker } from "../../src/worker/runtime";

/** A device run held until the gate lands its turn. */
interface Held {
  readonly options: RunMutationOptions;
  readonly resolve: (value: unknown) => void;
  readonly reject: (error: unknown) => void;
}

/** A runner every mutation of which the device runs, its turns landed by the gate. */
class DeviceRuns implements EmbeddedRunner {
  readonly identity = {
    read: () => Promise.resolve(undefined),
    set: () => Promise.resolve(),
  };
  readonly local = { configured: false };
  readonly schema = { read: () => Promise.resolve([]) };
  readonly rows = {
    read: () => Promise.resolve({ cursor: null, rows: [] }),
    write: () => Promise.resolve(),
    delete: () => Promise.resolve(),
    clear: () => Promise.resolve(),
  };
  readonly trace = new Trace("device");
  readonly changes = { subscribe: () => () => undefined };
  private readonly calls: Held[] = [];
  private answer: OnUpdateCallback | undefined;
  private readonly answered = Promise.withResolvers<void>();

  hosted(): boolean {
    return false;
  }

  get watched(): Promise<void> {
    return this.answered.promise;
  }

  query(): Promise<unknown> {
    return Promise.resolve(null);
  }

  mutation(_ref: unknown, _args: unknown, options: RunMutationOptions = {}): Promise<unknown> {
    return new Promise((resolve, reject) => this.calls.push({ options, resolve, reject }));
  }

  action(): Promise<unknown> {
    return Promise.resolve(null);
  }

  upload(): Promise<{ storageId: string }> {
    return Promise.resolve({ storageId: "" });
  }

  flush(): Promise<void> {
    return Promise.resolve();
  }

  share(): Promise<void> {
    return Promise.resolve();
  }

  report(): Promise<void> {
    return Promise.resolve();
  }

  watch(_ref: unknown, _args: unknown, callback: OnUpdateCallback): () => void {
    this.answer = callback;
    callback([], {});
    this.answered.resolve();
    return () => undefined;
  }

  /** One turn: the watch's answer and the call's settlement in one transition. */
  land(rows: readonly string[]): void {
    const held = this.calls.shift();
    if (held === undefined) return;
    const transition = new Transition();
    this.answer?.(rows, { transition });
    held.options.settled?.({ value: null }, transition);
    transition.end(undefined);
    held.resolve(null);
  }

  refuse(): void {
    const held = this.calls.shift();
    if (held === undefined) return;
    const error = new EmbeddedInvalidArgumentError("refused by the gate");
    held.options.settled?.({ error });
    held.reject(error);
  }
}

/** A page's port to a leader in this process, whose runner is `runs`; every frame is cloned. */
class PortRuns extends PortRunner<Link> {
  constructor(private readonly runs: DeviceRuns) {
    super();
  }

  hosted(): boolean {
    return false;
  }

  open(): Promise<void> {
    const runtime: Worker = Object.create(Worker.prototype);
    Object.assign(runtime, {
      pages: new Signal(undefined),
      trace: { moved: () => undefined },
      state: { kind: "open" },
      runner: this.runs,
      store: {
        identity: { held: () => () => undefined },
        scope: { attended: () => () => undefined, deposed: () => () => undefined },
      },
      supervise: () => undefined,
    });
    const leader = new Leader(
      runtime,
      { fence: "f", leaderId: "l" },
      { identity: Object.create(null), storagePath: "p" },
      { dead: () => undefined, attend: () => undefined },
    );
    const link: Link = {
      state: { kind: "sent" },
      ready: Promise.resolve(),
      runnerId: "page",
      port: {
        postMessage: (request: WorkerRequest) => leader.handle(runner, structuredClone(request)),
      },
    };
    const runner: RunnerState = {
      client: this.client,
      generation: 1,
      attach: { kind: "attached", provider: 1, gone: new AbortController() },
      hidden: false,
      landing: new Map(),
      framing: new Map(),
      id: "page",
      observed: false,
      post: (response: WorkerResponse) => this.receive(link, structuredClone(response)),
      sessions: 0,
      observers: { peers: 0, keys: 0 },
      remoteConfigured: false,
      watches: new Map(),
    };
    this.state = { kind: "live", link, forgone: false };
    return Promise.resolve();
  }

  reset(): Promise<void> {
    return Promise.resolve();
  }

  close(): Promise<void> {
    this.state = { kind: "closed" };
    return Promise.resolve();
  }

  protected release(): void {}
}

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

  static async device(calls: number, port: boolean): Promise<number> {
    const runs = new DeviceRuns();
    const client = new EmbeddedClient({ runner: port ? new PortRuns(runs) : runs });
    const rows = makeFunctionReference<"query", Record<string, never>, string[]>("rows:list");
    const write = makeFunctionReference<"mutation", { row: string }, null>("rows:write");
    const watch = client.watchQuery(rows, {});
    const read = (): string => JSON.stringify(watch.localQueryResult() ?? null);
    const heard: string[] = [];
    const stop = watch.onUpdate(() => heard.push(read()));
    await runs.watched;
    const landed: string[] = [];
    let missed = 0;
    for (let call = 0; call < calls; call += 1) {
      const row = `row${call}`;
      const before = JSON.stringify(landed);
      const laid = JSON.stringify([...landed, `optimistic ${row}`]);
      const called = client.mutation(
        write,
        { row },
        {
          optimisticUpdate: (store, { row: written }) =>
            store.setQuery(rows, {}, [
              ...(store.getQuery(rows, {}) ?? []),
              `optimistic ${written}`,
            ]),
        },
      );
      if (read() !== laid) missed += 1;
      heard.length = 0;
      if (call % 10 === 9) {
        runs.refuse();
        await called.catch(() => undefined);
        if (read() !== before) missed += 1;
        continue;
      }
      landed.push(row);
      const answer = JSON.stringify(landed);
      runs.land([...landed]);
      await called;
      for (const each of heard) if (each !== answer) missed += 1;
      if (read() !== answer) missed += 1;
    }
    stop();
    await client.close();
    return missed;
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
        "device optimistic",
        "calls whose update a listener missed or kept",
        20,
        await ShellCost.device(20, false),
        await ShellCost.device(200, false),
        0,
      ],
      [
        "S3",
        "device optimistic over a port",
        "calls whose update a listener missed or kept",
        20,
        await ShellCost.device(20, true),
        await ShellCost.device(200, true),
        0,
      ],
    ] as const;
    const lines = gates.map(([item, name, unit, n, at, atM, most]) => {
      const pass = at <= most && atM <= most;
      return `gate ${JSON.stringify({ item, gate: `${name} (TS)`, unit, n, m: 10 * n, at, atM, bound: `<= ${most}`, pass })}`;
    });
    return { lines, flat: lines.every((line) => line.includes('"pass":true')) };
  }
}
