/**
 * What a leader change costs the tabs of one scope ({@link FailoverRule}, {@link HandoffRule}): `n`
 * follower workers over one leader, `k` mutations in flight across them, sent and unanswered when
 * the leader dies; then a follower is promoted. Counted from the death until every call settled:
 * the frames the workers post on their channels and to their pages, by kind, the calls the new
 * leader makes into its store and runner, by path, and the sent mutations judged to replay under a receipt.
 * Channels, locks and the store are in-process stand-ins, so what the store does with each call
 * is the device gate's (`bench scale failover`).
 */
import { Coordinator } from "../../src/browser/coordinator/runtime";
import type {
  BroadcastChannelLike,
  Frame,
  LockManagerLike,
} from "../../src/browser/coordinator/protocol";
import type { Attach } from "../../src/storage/binding";
import { BundleIdentity } from "../../src/worker/identity";
import type { WorkerRequest, WorkerResponse } from "../../src/worker/protocol";
import { Worker } from "../../src/worker/runtime";
import type {
  Failover as FailoverRule,
  Handoff as HandoffRule,
} from "../../../../docs/spec/runtime/tabs.yaml";

type Counts = Map<string, number>;

class Tally {
  readonly counts: Counts = new Map();

  count(key: string): void {
    this.counts.set(key, (this.counts.get(key) ?? 0) + 1);
  }
}

/** Named channels: a frame reaches every other open handle of its name, a task later. */
class Hub {
  private readonly open = new Map<string, Set<Handle>>();

  constructor(private readonly tally: Tally) {}

  handle(name: string, owner: string): Handle {
    const handle = new Handle(this, name, owner);
    let held = this.open.get(name);
    if (held === undefined) this.open.set(name, (held = new Set()));
    held.add(handle);
    return handle;
  }

  post(from: Handle, frame: Frame): void {
    this.tally.count(`channel ${frame.op}`);
    for (const handle of this.open.get(from.name) ?? []) {
      if (handle === from) continue;
      const data = structuredClone(frame);
      setImmediate(() => handle.deliver(data));
    }
  }

  drop(handle: Handle): void {
    this.open.get(handle.name)?.delete(handle);
  }

  /** Every handle `owner` holds closes at once: its worker died. */
  kill(owner: string): void {
    for (const held of this.open.values())
      for (const handle of held) if (handle.owner === owner) held.delete(handle);
  }
}

class Handle implements BroadcastChannelLike {
  private readonly listeners = new Set<(event: { data: Frame }) => void>();

  constructor(
    private readonly hub: Hub,
    readonly name: string,
    readonly owner: string,
  ) {}

  addEventListener(_: "message", callback: (event: { data: Frame }) => void): void {
    this.listeners.add(callback);
  }

  removeEventListener(_: "message", callback: (event: { data: Frame }) => void): void {
    this.listeners.delete(callback);
  }

  postMessage(message: Frame): void {
    this.hub.post(this, message);
  }

  close(): void {
    this.hub.drop(this);
  }

  deliver(data: Frame): void {
    for (const listener of this.listeners) listener({ data });
  }
}

/** Web Locks by name: a request waits for the holder's callback to settle, then is granted. */
class Locks {
  private readonly held = new Map<string, { owner: string; release: () => void }>();
  private readonly queued = new Map<string, Array<() => void>>();

  manager(owner: string): LockManagerLike {
    return {
      request: <T>(name: string, callback: () => T | Promise<T>) =>
        new Promise<T>((resolve, reject) => {
          const grant = () => {
            const released = Promise.withResolvers<void>();
            this.held.set(name, { owner, release: () => released.resolve() });
            void Promise.race([Promise.resolve().then(callback), released.promise]).then(
              (value) => {
                this.free(name);
                resolve(value as T);
              },
              (error: unknown) => {
                this.free(name);
                reject(error);
              },
            );
          };
          if (this.held.has(name)) {
            const waiting = this.queued.get(name) ?? [];
            waiting.push(grant);
            this.queued.set(name, waiting);
          } else grant();
        }),
    };
  }

  private free(name: string): void {
    this.held.delete(name);
    const next = this.queued.get(name)?.shift();
    if (next) setImmediate(next);
  }

  /** Every lock `owner` holds is released: its worker died. */
  kill(owner: string): void {
    for (const held of this.held.values()) if (held.owner === owner) held.release();
  }
}

export class FailoverCost {
  private static async drain(): Promise<void> {
    for (let turn = 0; turn < 64; turn += 1) await new Promise((resolve) => setImmediate(resolve));
  }

  /** A store stand-in: each member answers, counting the calls of a runtime once `counting`. */
  private static runtime(tally: Tally, name: string, counting: () => boolean, hang: boolean) {
    let providers = 0;
    const count = (path: string) => {
      if (counting()) tally.count(`${name} ${path}`);
    };
    const runtime: Worker = Object.create(Worker.prototype);
    Object.assign(runtime, {
      state: "open",
      page: undefined,
      abandon: () => undefined,
      supervise: () => undefined,
      close: async () => undefined,
      remote: { adopt: () => true, ensure: async () => undefined, frame: undefined },
      store: {
        scope: {
          fence: {
            write: async (floor?: string) => {
              count("store.scope.fence.write");
              return String(Number(floor ?? "0") + 1);
            },
          },
          attach: async (_worker: string, attach: Attach) => {
            count("store.scope.attach");
            for (const carried of attach.carried)
              if (carried.kind === "mutation" && carried.sent && counting()) tally.count("replays");
            return {
              provider: ++providers,
              fates: attach.carried.map(({ kind, sent, mutationId }) =>
                kind === "mutation" && sent
                  ? mutationId === undefined
                    ? "indeterminate"
                    : "receipt"
                  : "run",
              ),
            };
          },
          ack: () => count("store.scope.ack"),
          gone: () => count("store.scope.gone"),
          heard: () => count("store.scope.heard"),
          attended: () => () => undefined,
          deposed: () => () => undefined,
        },
        identity: {
          set: async () => count("store.identity.set"),
          held: () => () => undefined,
        },
      },
      runner: {
        local: { ready: Promise.resolve(), configured: false },
        mutation: () => {
          count("runner.mutation");
          return hang ? new Promise(() => undefined) : Promise.resolve(null);
        },
      },
    });
    return runtime;
  }

  static async measure(n: number, k: number): Promise<{ counts: Counts; settled: number }> {
    const tally = new Tally();
    const hub = new Hub(tally);
    const locks = new Locks();
    const bundle = new BundleIdentity("m", "s");
    const identity = bundle.runtime("store");
    let counting = false;
    let settled = 0;
    const open = (id: string, owner: boolean, hang: boolean) => {
      const global = {
        postMessage: (response: WorkerResponse) => {
          if (counting) tally.count(`page ${response.op}`);
          if (counting && response.op === "result" && response.id >= 1_000) settled += 1;
        },
      };
      const coordinator = new Coordinator(
        {
          client: id,
          generation: 1,
          id: 0,
          identity,
          op: "init",
          runnerId: id,
          storagePath: "p",
          storageOwner: owner,
        },
        bundle,
        global,
        locks.manager(id),
        { open: (name) => hub.handle(name, id) },
        async () => FailoverCost.runtime(tally, id, () => counting, hang),
        async () => undefined,
      );
      void coordinator.start();
      return coordinator;
    };
    open("leader", true, true);
    await FailoverCost.drain();
    const followers = Array.from({ length: n }, (_, at) => open(`page${at}`, false, false));
    await FailoverCost.drain();
    for (let call = 0; call < k; call += 1) {
      const follower = followers[call % n];
      const request: WorkerRequest = {
        args: ["notes:add", {}, { mutationId: `m${call}` }],
        id: 1_000 + call,
        op: "call",
        path: "mutation",
      };
      follower?.handle(request);
    }
    await FailoverCost.drain();
    counting = true;
    hub.kill("leader");
    locks.kill("leader");
    followers[0]?.handle({ id: 1, op: "owner" });
    await FailoverCost.drain();
    tally.counts.set("settled", settled);
    return { counts: new Map(tally.counts), settled };
  }

  static async lines(): Promise<{ lines: string[]; flat: boolean }> {
    const n = 10;
    const k = 100;
    const [small, large] = [
      await FailoverCost.measure(n, k),
      await FailoverCost.measure(10 * n, k),
    ];
    const keys = [...new Set([...small.counts.keys(), ...large.counts.keys()])].sort();
    const lines = keys.map((key) => {
      const at = small.counts.get(key) ?? 0;
      const atM = large.counts.get(key) ?? 0;
      return `gate ${JSON.stringify({ item: "C1", gate: `failover ${key} (TS)`, unit: `per leader change, ${k} in flight`, n, m: 10 * n, at, atM, bound: "report", pass: true })}`;
    });
    const exact = small.settled === k && large.settled === k;
    lines.push(
      `gate ${JSON.stringify({ item: "C1", gate: "failover settles each call once (TS)", unit: "calls settled", n, m: 10 * n, at: small.settled, atM: large.settled, bound: `= ${k}`, pass: exact })}`,
    );
    return { lines, flat: exact };
  }
}
