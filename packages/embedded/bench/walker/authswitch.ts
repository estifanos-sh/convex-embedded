/**
 * What a page's `setAuth` costs its host ({@link InPlace}): a client over
 * a page's worker, `n` watches open, sets a new token source. Counted are the frames the page and
 * its worker exchange (each a structured clone), by kind, and the calls the worker's leader makes
 * into the store, the core's runner and the replication session, by path. The store is a counting
 * stand-in, so what the core does with each call is the device gate's (`bench scale auth`).
 */
import { makeFunctionReference } from "convex/server";

import { EmbeddedClient } from "../../src/client/client";
import { Leader, type RunnerState } from "../../src/worker/leader";
import { PortRunner, type Link } from "../../src/worker/port";
import type { WorkerRequest, WorkerResponse } from "../../src/worker/protocol";
import { WorkerRemote } from "../../src/worker/remote";
import { Worker } from "../../src/worker/runtime";
import type { InPlace } from "../../../../docs/spec/sync/auth/switch.yaml";

type Counts = Map<string, number>;

class Tally {
  readonly counts: Counts = new Map();
  private providers = 0;

  count(key: string): void {
    this.counts.set(key, (this.counts.get(key) ?? 0) + 1);
  }

  /** Every member a leader reads under `path` answers as a store would, counting each call. */
  surface(path: string): unknown {
    const target = function () {};
    return new Proxy(target, {
      get: (_, key) => {
        if (typeof key !== "string" || key === "then" || key === "frame") return undefined;
        return this.surface(`${path}.${key}`);
      },
      apply: () => {
        this.count(path);
        if (path.endsWith(".attach"))
          return Promise.resolve({ provider: ++this.providers, fates: [] });
        if (path === "runner.watch") return () => this.count("runner.watch.stop");
        if (/\.(held|subscribe|reported|turned|entered|faulted|attended|deposed|write)$/.test(path))
          return () => undefined;
        if (path.endsWith(".adopt")) return true;
        return Promise.resolve(undefined);
      },
    });
  }
}

class Looped extends PortRunner {
  constructor(
    private readonly into: (request: WorkerRequest) => void,
    readonly tally: Tally,
  ) {
    super();
  }

  hosted(): boolean {
    return false;
  }

  async open(): Promise<void> {
    const link: Link = {
      ready: Promise.resolve(),
      sent: true,
      runnerId: "page",
      port: {
        postMessage: (request) => {
          this.tally.count(`page->worker ${request.op}`);
          this.into(structuredClone(request));
        },
      },
    };
    this.link = link;
  }

  answer(response: WorkerResponse): void {
    const link = this.link;
    if (link === undefined) return;
    this.tally.count(`worker->page ${response.op}`);
    this.receive(link, structuredClone(response));
  }

  async reset(): Promise<void> {}

  async close(): Promise<void> {}

  protected release(): void {}
}

export class AuthSwitchCost {
  /** Settles every frame and promise the switch set moving: the loop is in-process. */
  private static async drain(tally: Tally): Promise<void> {
    let seen = -1;
    for (;;) {
      const total = [...tally.counts.values()].reduce((sum, at) => sum + at, 0);
      if (total === seen) return;
      seen = total;
      for (let turn = 0; turn < 8; turn += 1) await new Promise((resolve) => setImmediate(resolve));
    }
  }

  static async measure(n: number): Promise<Counts> {
    const tally = new Tally();
    const runtime: Worker = Object.create(Worker.prototype);
    Object.assign(runtime, {
      abandon: () => undefined,
      runner: tally.surface("runner"),
      store: tally.surface("store"),
      supervise: () => undefined,
    });
    const performers = { dialer: tally.surface("dialer"), transfer: tally.surface("transfer") };
    Object.assign(runtime, {
      remote: new WorkerRemote(
        runtime,
        performers as ConstructorParameters<typeof WorkerRemote>[1],
      ),
    });
    const leader = new Leader(
      runtime,
      { fence: "f", leaderId: "l" },
      { identity: Object.create(null), storagePath: "p" },
      { dead: () => undefined, attend: () => undefined },
    );
    let page: Looped | undefined;
    const state: RunnerState = {
      client: "t",
      generation: 1,
      gone: new AbortController(),
      landing: new Map(),
      framing: new Map(),
      id: "page",
      observed: false,
      post: (response: WorkerResponse) => page?.answer(response),
      sessions: 0,
      remoteConfigured: true,
      watches: new Map(),
    };
    page = new Looped((request) => leader.handle(state, request), tally);
    await leader.attach(state, [], { carries: false, held: false, reset: false });
    const init = {
      contractId: "c",
      moduleGraphHash: "m",
      schemaHash: "s",
      url: "https://device.example",
    };
    await runtime.remote.ensure(init);
    const client = new EmbeddedClient({ hosted: { url: "https://device.example" }, runner: page });
    await client.open();
    const query = makeFunctionReference<"query">("notes:list");
    client.setAuth(async () => "first");
    for (let at = 0; at < n; at += 1) client.watchQuery(query, { at }).onUpdate(() => undefined);
    await AuthSwitchCost.drain(tally);
    tally.counts.clear();
    client.setAuth(async () => "second");
    await AuthSwitchCost.drain(tally);
    return new Map(tally.counts);
  }

  static async lines(): Promise<{ lines: string[]; flat: boolean }> {
    const n = 10;
    const [small, large] = [await AuthSwitchCost.measure(n), await AuthSwitchCost.measure(10 * n)];
    const keys = [...new Set([...small.keys(), ...large.keys()])].sort();
    const lines = keys.map((key) => {
      const at = small.get(key) ?? 0;
      const atM = large.get(key) ?? 0;
      return `gate ${JSON.stringify({ item: "A1", gate: `auth switch ${key} (TS)`, unit: "per setAuth", n, m: 10 * n, at, atM, bound: "report", pass: true })}`;
    });
    const total = (counts: Counts) => [...counts.values()].reduce((sum, at) => sum + at, 0);
    lines.push(
      `gate ${JSON.stringify({ item: "A1", gate: "auth switch host work (TS)", unit: "frames and calls per setAuth", n, m: 10 * n, at: total(small), atM: total(large), bound: "report", pass: true })}`,
    );
    return { lines, flat: true };
  }
}
