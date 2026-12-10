/**
 * The messages one mutation crosses between a page and its worker (B7, {@link Law}): a
 * page with `n` watches open makes one mutation, whose turn of the core answers every watch,
 * settles the call and takes it, in the order the core's performer tells them (the watches'
 * answers, then the call's answer, then `taken`). Counted are the frames each way, each a
 * structured clone, from the call until nothing is in flight; the floor is one each way whatever
 * `n`, the page's acknowledgement riding its next frame to the worker ({@link Receipt}).
 */
import { makeFunctionReference } from "convex/server";

import type { RunMutationOptions } from "../../src/client/runner";
import type { OnUpdateCallback } from "../../src/client/watch";
import { Transition } from "../../src/lib/transition";
import { Leader, type RunnerState } from "../../src/worker/leader";
import { PortRunner, type Link } from "../../src/worker/port";
import type { WorkerRequest, WorkerResponse } from "../../src/worker/protocol";
import { Worker } from "../../src/worker/runtime";
import type { Transition as Law } from "../../../../docs/spec/queries/watches.yaml";
import type { Receipt } from "../../../../docs/spec/runtime/tabs.yaml";
import { Signal } from "../../src/lib/signal";
import type { WorkerPage } from "../../src/worker/runtime";

type Counts = Map<string, number>;

/** The core's runner as the leader reaches it: one turn a mutation, told in the performer's order. */
class Turns {
  private readonly watched: OnUpdateCallback[] = [];

  watch(_name: string, _args: unknown, callback: OnUpdateCallback): () => void {
    this.watched.push(callback);
    return () => undefined;
  }

  mutation(_name: string, _args: unknown, options: RunMutationOptions): Promise<unknown> {
    return new Promise((resolve) => {
      const transition = new Transition(1);
      for (const callback of this.watched) callback([], { transition });
      transition.defer(() => {
        options.settled?.({ value: null }, transition);
        resolve(null);
      });
      transition.defer(() => options.taken?.(transition));
      transition.end(undefined);
    });
  }
}

class Page extends PortRunner {
  readonly counts: Counts = new Map();

  constructor(private readonly into: (request: WorkerRequest) => void) {
    super();
  }

  private count(key: string): void {
    this.counts.set(key, (this.counts.get(key) ?? 0) + 1);
  }

  hosted(): boolean {
    return false;
  }

  protected override get acknowledges(): boolean {
    return true;
  }

  async open(): Promise<void> {
    const link: Link = {
      ready: Promise.resolve(),
      state: { kind: "sent" },
      runnerId: "page",
      port: {
        postMessage: (request) => {
          this.count(`page->worker ${request.op}`);
          this.into(structuredClone(request));
        },
      },
    };
    this.state = { kind: "live", link, forgone: false };
  }

  answer(response: WorkerResponse): void {
    const link = this.link;
    if (link === undefined) return;
    this.count(`worker->page ${response.op}`);
    this.receive(link, structuredClone(response));
  }

  async reset(): Promise<void> {}

  async close(): Promise<void> {}

  protected release(): void {}
}

export class PostCost {
  /** Settles every frame and promise in flight: the loop is in-process. */
  private static async drain(counts: Counts): Promise<void> {
    let seen = -1;
    for (;;) {
      const total = [...counts.values()].reduce((sum, at) => sum + at, 0);
      if (total === seen) return;
      seen = total;
      for (let turn = 0; turn < 8; turn += 1) await new Promise((resolve) => setImmediate(resolve));
    }
  }

  static async measure(n: number): Promise<Counts> {
    const runtime: Worker = Object.create(Worker.prototype);
    Object.assign(runtime, {
      state: { kind: "open" },
      pages: new Signal<WorkerPage | undefined>(undefined),
      abandon: () => undefined,
      runner: new Turns(),
      store: {
        identity: { held: () => () => undefined },
        scope: {
          attach: () => Promise.resolve({ provider: 1, fates: [] }),
          attended: () => () => undefined,
          deposed: () => () => undefined,
        },
      },
      remote: { frame: undefined },
      supervise: () => undefined,
    });
    const leader = new Leader(
      runtime,
      { fence: "f", leaderId: "l" },
      { identity: Object.create(null), storagePath: "p" },
      { dead: () => undefined, attend: () => undefined },
    );
    let page: Page | undefined;
    const state: RunnerState = {
      client: "t",
      generation: 1,
      attach: { kind: "unattached", gone: new AbortController() },
      hidden: false,
      landing: new Map(),
      framing: new Map(),
      id: "page",
      observed: false,
      post: (response: WorkerResponse) => page?.answer(response),
      sessions: 0,
      observers: { peers: 0, keys: 0 },
      remoteConfigured: false,
      watches: new Map(),
    };
    page = new Page((request) => leader.handle(state, request));
    await leader.attach(state, [], { carries: false, held: false, reset: false });
    await page.open();
    const query = makeFunctionReference<"query">("notes:list");
    for (let at = 0; at < n; at += 1) page.watch(query, { at }, () => undefined);
    await PostCost.drain(page.counts);
    page.counts.clear();
    await page.mutation(makeFunctionReference<"mutation">("notes:write"), {});
    await PostCost.drain(page.counts);
    return new Map(page.counts);
  }

  static async lines(): Promise<{ lines: string[]; flat: boolean }> {
    const n = 1;
    const [small, large] = [await PostCost.measure(n), await PostCost.measure(10 * n)];
    const lines: string[] = [];
    const total = (counts: Counts) => [...counts.values()].reduce((sum, at) => sum + at, 0);
    const [at, atM, most] = [total(small), total(large), 2];
    const pass = at <= most && atM <= most;
    lines.push(
      `gate ${JSON.stringify({ item: "B7", gate: "mutation messages (TS)", unit: "messages a mutation, both ways", n, m: 10 * n, at, atM, bound: `<= ${most}`, pass })}`,
    );
    return { lines, flat: pass };
  }
}
