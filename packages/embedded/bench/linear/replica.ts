import { mkdir, readdir, rm } from "node:fs/promises";
import { basename, dirname, join } from "node:path";

import type { FunctionReference, FunctionReturnType, OptionalRestArgs } from "convex/server";
import type { Value } from "convex/values";

import type { EmbeddedClient, Watch } from "../../src/client/client";
import type { EmbeddedConnectionState, PeersState } from "../../src/client/connection";
import { handle } from "../../src/client/handle";
import type { Attributes, Span } from "../../src/client/trace";
import type { Breaks, Speaks } from "./tamper";
import { Threaded, type Crossed, type Instruments, type Denial } from "./threaded";
import type { Closed, Held } from "../../../../docs/spec/sync/pages.yaml";
import type { Terminal } from "../../../../docs/spec/sync/replication.yaml";
import type { Carried } from "../../../../docs/spec/sync/reset.md";

/** What a product check's device drives: its store on a host, replicating while online. */
export interface ReplicaPort {
  /** The latest refusal a watch answered. */
  readonly refused: string | undefined;
  /** Why the device is not replicating, read off its connection. */
  readonly fault: string | undefined;
  open(online: boolean): Promise<void>;
  close(): Promise<void>;
  destroy(): Promise<void>;
  mutation(reference: FunctionReference<"mutation">, args: Record<string, Value>): Promise<unknown>;
  query(reference: FunctionReference<"query">, args: Record<string, Value>): Promise<unknown>;
  until(
    reference: FunctionReference<"query">,
    args: Record<string, Value>,
    settled: (answer: unknown) => boolean,
  ): Promise<unknown>;
  watch(
    reference: FunctionReference<"query">,
    args: Record<string, Value>,
    answered: (answer: unknown) => void,
  ): () => void;
  ahead(): Promise<boolean>;
  idle(): Promise<void>;
  state(): unknown;
  stall(): Promise<string | undefined>;
  /** Resolves with the client's connection state once it satisfies `reached`. */
  reach(reached: (state: EmbeddedConnectionState) => boolean): Promise<EmbeddedConnectionState>;
}

/**
 * A device the replication workloads measure: the embedded store in this Node process, on the
 * addon an application loads, run as the product runs it, on a thread of its own, replicating
 * with the deployment at `url` while it is online and running on what it holds while it is not.
 */
export class Replica implements ReplicaPort {
  private device: Threaded | undefined;

  /** `path` is the store's file; its engine keeps its other files beside it. */
  constructor(
    private readonly path: string,
    private readonly url: string,
    private readonly instruments: Instruments = {},
  ) {}

  /** Opens the store, replicating when `online`. */
  async open(online: boolean): Promise<void> {
    await mkdir(dirname(this.path), { recursive: true });
    const device = new Threaded(this.path, online ? this.url : undefined, this.instruments);
    device.client.trace.subscribe((span) => this.count(span));
    device.client[handle].connection.subscribe(({ replication }) => {
      if (replication.status !== "error") this.#ended = undefined;
    });
    this.instruments.recorded?.watch(device.client.trace);
    await device.client.open();
    this.device = device;
  }

  /** Totals of the spans the client published, by `name` and `name.attribute`. */
  readonly split = new Map<string, number>();

  /** The latest refusal a watch answered, for a workload that reports why it stalled. */
  refused: string | undefined;

  /** The attributes of the latest closed span of each name. */
  readonly latest = new Map<string, Attributes>();

  /** Each replicated mutation's settlement, as its `client.mutation` span closed, in order. */
  readonly settled: Attributes[] = [];

  /** Each `retained` event the client's ticks published: a revision kept, with its `cause`. */
  readonly retained: Attributes[] = [];

  /** Beside `settled`, how many revisions its settlement names as its own. */
  readonly claimed: number[] = [];

  readonly #claimed = new Set<string>();

  /** Each `retained` revision no settlement names, and whether its cause is a flip. */
  readonly #unclaimed = new Map<string, boolean>();

  /** The `retained` flips no settlement names: writes answered merged and refused after. */
  get unclaimed(): number {
    return [...this.#unclaimed.values()].filter(Boolean).length;
  }

  /** The `retained` archives no settlement names: a release's or a page's, its write's Head or `none`. */
  get kept(): number {
    return [...this.#unclaimed.values()].filter((flip) => !flip).length;
  }

  readonly #waiters: {
    readonly events: readonly Attributes[];
    readonly count: number;
    readonly resolve: () => void;
  }[] = [];

  /** Resolves once `events` (`settled` or `retained`) holds `count` events. */
  holding(events: readonly Attributes[], count: number): Promise<void> {
    if (events.length >= count) return Promise.resolve();
    return new Promise((resolve) => this.#waiters.push({ events, count, resolve }));
  }

  /**
   * The push calls the deployment failed untyped (`embedded:push failed: ...`), and the last push
   * error a tick reported (`push.error`): such a failure, or a settle that failed.
   */
  readonly pushes: { failed: number; error: string | undefined } = { failed: 0, error: undefined };

  readonly #ticked: (() => void)[] = [];

  /**
   * Whether replication ended for good, as the core's `replication.ended` span reports it, while
   * its state reads `error`: only the host's next start or the network coming back moves it
   * ({@link Terminal}).
   */
  #ended: string | undefined;

  /** The failure the core's last `replication.ended` span reported, kept whatever the state reads. */
  #reported: string | undefined;

  /** The waits a report of replication's end wakes. */
  readonly #ending: (() => void)[] = [];

  /**
   * Resolves with the failure replication ended by once the core reports its end
   * (`replication.ended`): a driver's fault, or a reopen of the store that failed, which ends the
   * store under every call after ({@link Carried}).
   */
  ended(): Promise<string> {
    return new Promise((resolve) => {
      const wake = () => {
        if (this.#reported === undefined) return;
        this.#ending.splice(this.#ending.indexOf(wake), 1);
        resolve(this.#reported);
      };
      this.#ending.push(wake);
      wake();
    });
  }

  /** Resolves once the client's next span ends: a tick of its core, which the store acts in. */
  ticked(): Promise<void> {
    return new Promise((resolve) => this.#ticked.push(resolve));
  }

  private count(span: Span): void {
    if (span.end === undefined) return;
    for (const resolve of this.#ticked.splice(0)) resolve();
    if (span.name === "replication.ended") {
      this.#ended = span.failure?.message ?? "replication ended";
      this.#reported = this.#ended;
      for (const wake of this.#ending.slice()) wake();
    }
    this.latest.set(span.name, span.attributes);
    const failed = span.attributes["push.error"];
    if (typeof failed === "string") {
      if (failed.startsWith("embedded:push failed")) this.pushes.failed += 1;
      this.pushes.error = failed;
    }
    if (span.name === "client.mutation" && span.attributes["mutation"] !== undefined) {
      const { revisions, ...settled } = span.attributes;
      this.settled.push({
        ...settled,
        revisions,
        ...(span.failure === undefined ? {} : { cause: span.failure.message }),
        ...(span.failure?.code === undefined ? {} : { code: span.failure.code }),
      });
      const named = Array.isArray(revisions) ? revisions.map(String) : [];
      for (const rev of named) if (!this.#unclaimed.delete(rev)) this.#claimed.add(rev);
      this.claimed.push(named.length);
    }
    for (const event of span.events)
      if (event.name === "retained" && event.attributes !== undefined) {
        this.retained.push(event.attributes);
        const rev = event.attributes["rev"];
        if (typeof rev === "string" && !this.#claimed.has(rev))
          this.#unclaimed.set(rev, event.attributes["cause"] === "flip");
      }
    for (const waiter of this.#waiters.filter(({ events, count }) => events.length >= count)) {
      this.#waiters.splice(this.#waiters.indexOf(waiter), 1);
      waiter.resolve();
    }
    const add = (key: string, value: number) =>
      this.split.set(key, (this.split.get(key) ?? 0) + value);
    add(`${span.name}.count`, 1);
    add(`${span.name}.ms`, span.end - span.start);
    for (const [key, value] of Object.entries(span.attributes))
      if (typeof value === "number") add(`${span.name}.${key}`, value);
  }

  mutation(
    reference: FunctionReference<"mutation">,
    args: Record<string, Value>,
  ): Promise<unknown> {
    return this.client().mutation(reference, args);
  }

  /** Signs the device in mid-session, as an application's `setAuth` after open does. */
  auth(token: () => Promise<string>, changed: (signedIn: boolean) => void): void {
    this.client().setAuth(token, changed);
  }

  /** Signs the device out, as an application's `clearAuth` does. */
  signOut(): void {
    this.client().clearAuth();
  }

  /** Runs a device-only action of the bench's application. */
  action<Action extends FunctionReference<"action">>(
    reference: Action,
    ...args: OptionalRestArgs<Action>
  ): Promise<FunctionReturnType<Action>> {
    return this.client().action(reference, ...args);
  }

  /** Runs the deployment's action `reference`, which the device sends on its session. */
  deployed(reference: FunctionReference<"action">, args: Record<string, Value>): Promise<unknown> {
    return this.client().action(reference, args);
  }

  /** Runs `reference` on the device: from its store alone while it is offline. */
  query(reference: FunctionReference<"query">, args: Record<string, Value>): Promise<unknown> {
    return this.client().query(reference, args);
  }

  /**
   * Watches `reference` until an answer satisfies `settled`, which it then returns, and stops the
   * watch: a drop, so the query's rows leave unless another watch holds them ({@link Held}).
   */
  until<T>(
    reference: FunctionReference<"query">,
    args: Record<string, Value>,
    settled: (answer: T) => boolean,
  ): Promise<T> {
    return this.settle(reference, args, settled, true);
  }

  /**
   * As {@link until}, but the watch stays until the client closes, as an application showing the
   * query keeps it: the device holds what the query reads, across a reopen too ({@link Closed}).
   */
  hold<T>(
    reference: FunctionReference<"query">,
    args: Record<string, Value>,
    settled: (answer: T) => boolean,
  ): Promise<T> {
    return this.settle(reference, args, settled, false);
  }

  private settle<T>(
    reference: FunctionReference<"query">,
    args: Record<string, Value>,
    settled: (answer: T) => boolean,
    drop: boolean,
  ): Promise<T> {
    const watch: Watch<T> = this.client().watchQuery(reference, args);
    return new Promise<T>((resolve) => {
      let done = false;
      const check = () => {
        if (done) return;
        let answer: T | undefined;
        try {
          answer = watch.localQueryResult();
        } catch (error) {
          // A refused page is reported to its watch and asked again until it lands.
          this.refused = String(error).slice(0, 300);
          return;
        }
        if (answer === undefined || !settled(answer)) return;
        done = true;
        if (drop) stop();
        resolve(answer);
      };
      const stop = watch.onUpdate(check);
      check();
    });
  }

  /**
   * Calls `answered` with each answer of `reference` the device's watch gives, `failed` with
   * each error it answers and `loading` with each update that leaves it loading; answers its stop.
   */
  watch<T>(
    reference: FunctionReference<"query">,
    args: Record<string, Value>,
    answered: (answer: T) => void,
    failed?: (error: unknown) => void,
    loading?: () => void,
  ): () => void {
    const watch: Watch<T> = this.client().watchQuery(reference, args);
    const check = () => {
      let answer: T | undefined;
      try {
        answer = watch.localQueryResult();
      } catch (error) {
        this.refused = String(error).slice(0, 300);
        failed?.(error);
        return;
      }
      if (answer !== undefined) answered(answer);
      else loading?.();
    };
    const stop = watch.onUpdate(check);
    check();
    return stop;
  }

  /**
   * Watches every query of `watched` and, on each update any of them is handed, calls `seen` with
   * what each answers then, `undefined` while it loads: Convex's client lands a transition's
   * results in every query before it notifies any, so each call shows one transition whole.
   */
  together(
    watched: readonly { reference: FunctionReference<"query">; args: Record<string, Value> }[],
    seen: (answers: unknown[]) => void,
  ): () => void {
    const watches: Watch<unknown>[] = watched.map(({ reference, args }) =>
      this.client().watchQuery(reference, args),
    );
    const read = () =>
      seen(
        watches.map((watch) => {
          try {
            return watch.localQueryResult();
          } catch {
            return undefined;
          }
        }),
      );
    const stops = watches.map((watch) => watch.onUpdate(read));
    return () => {
      for (const stop of stops) stop();
    };
  }

  /**
   * Clears the signed-in user's partition as the client's `clear()` does: its rows go, and the
   * store takes a fresh replica, keeping the one it left for the deployment to retire.
   */
  clear(): Promise<void> {
    return this.client().clear();
  }

  /**
   * Whether the store holds the row, read at once from its current state as devtools reads rows:
   * no query runs, so the read holds nothing and waits for nothing.
   */
  holds(table: string, id: string): Promise<boolean> {
    return this.opened.holds(table, id);
  }

  /** Whether the device still owes a write: its replication is not online and idle. */
  ahead(): Promise<boolean> {
    if (this.device === undefined) return Promise.resolve(true);
    const { replication } = this.device.client[handle].connection.get();
    return Promise.resolve(!(replication.status === "online" && replication.sync === "idle"));
  }

  /** What crossed between the device's threads since the last call, counting on while `on`. */
  /** Node's own modules the store's thread has loaded. */
  builtins(): Promise<string[]> {
    return this.opened.builtins();
  }

  meter(): Promise<unknown> {
    return this.opened.meter();
  }

  frames(): Promise<unknown> {
    return this.opened.frames();
  }

  /** What the device's endpoint carried since it opened. */
  peered(): Promise<unknown> {
    return this.opened.peered();
  }

  /**
   * Resolves with the account scope's links once it holds `want` of them
   * (docs/spec/sync/peers.yaml, Observed).
   */
  linked(want = 1): Promise<number> {
    const client = this.client();
    return new Promise((resolve) => {
      const now = client.peers()?.links ?? 0;
      if (now >= want) return resolve(now);
      const stop = client.subscribeToPeers((peers) => {
        const links = peers?.links ?? 0;
        if (links < want) return;
        stop();
        resolve(links);
      });
    });
  }

  /**
   * Resolves with the peer report once the account scope holds no link (docs/spec/sync/peers.yaml,
   * Observed).
   */
  unlinked(): Promise<PeersState | undefined> {
    const client = this.client();
    return new Promise((resolve) => {
      const now = client.peers();
      if ((now?.links ?? 0) === 0) return resolve(now);
      const stop = client.subscribeToPeers((peers) => {
        if ((peers?.links ?? 0) !== 0) return;
        stop();
        resolve(peers);
      });
    });
  }

  /** The client the device's application holds. */
  get embedded(): EmbeddedClient {
    return this.client();
  }

  flush(): Promise<void> {
    return this.client().flush();
  }

  calls(): ReturnType<Threaded["calls"]> {
    return this.opened.calls();
  }

  crossings(on: boolean): Promise<Crossed> {
    return this.opened.count(on);
  }

  /** Stops handing this thread the socket's frames. */
  untap(): void {
    this.opened.untap();
  }

  /** Arms or disarms the received frames' tamper (`tamper.ts`); answers the frames it altered. */
  tamper(breaks: Breaks | null): Promise<number> {
    return this.opened.tamper(breaks);
  }

  tampered(count: number): Promise<void> {
    return this.opened.tampered(count);
  }

  /** Builds `speaks` against another wire contract, or neither on `null` (`tamper.ts`). */
  speaks(speaks: Speaks | null): Promise<void> {
    return this.opened.speaks(speaks);
  }

  /** A deploy of this device's contract (`Tamper.deploy`), running its foreign queries again through `run`. */
  deploy(
    answer: unknown,
    run: (udfPath: string, args: unknown) => Promise<unknown>,
  ): Promise<void> {
    return this.opened.deploy(answer, run);
  }

  /** Posts `blob` to the local upload URL `url` a mutation minted, as an application's `fetch` does. */
  upload(url: string, blob: Blob): Promise<{ storageId: string }> {
    return this.client()[handle].upload(url, blob);
  }

  /** The type and bytes of an object URL an answer of this device carried. */
  resolve(url: string): Promise<{ type: string; bytes: ArrayBuffer } | undefined> {
    return this.opened.resolve(url);
  }

  /** Hands the core the network's change, as a browser's `online` and `offline` events do. */
  online(online: boolean): Promise<void> {
    return this.opened.online(online);
  }

  /** Withholds every download from now as `downloads` says, garbling uploads while `garbles`. */
  withhold(downloads: Denial, garbles = false): Promise<void> {
    return this.opened.withhold(downloads, garbles);
  }

  /** Arms the store thread's fault: every store turn from the next on throws. */
  fail(): Promise<void> {
    return this.opened.fault();
  }

  /** Fails the landing of the next `count` publications' edits; answers the landings failed so far. */
  unland(count: number): Promise<number> {
    return this.opened.unland(count);
  }

  /** The device's network, which its store's thread dials over. */
  get network(): Threaded["network"] {
    return this.opened.network;
  }

  /** The client's connection state, for a workload that reports where it stalled. */
  state(): unknown {
    return this.client()[handle].connection.get();
  }

  /** The writes the device committed and the deployment has not settled. */
  inflight(): number {
    return this.client()[handle].connection.get().session.inflightMutations;
  }

  stall(): Promise<string | undefined> {
    return this.opened.stall();
  }

  /**
   * Why the device is not replicating, read off its connection: the error its local runtime
   * failed with, or its replication blocked or ended with; and the last push the deployment failed,
   * which a stall's queued writes wait on.
   */
  get fault(): string | undefined {
    if (this.device === undefined) return undefined;
    const { local, replication } = this.device.client[handle].connection.get();
    const held = local.status === "failed" ? local : replication;
    const { failed, error } = this.pushes;
    const said = [
      ...("error" in held ? [`${held.error.code}: ${held.error.message}`] : []),
      ...(error === undefined
        ? []
        : [`${failed} push calls failed untyped; the last push error: ${error}`]),
    ];
    return said.length === 0 ? undefined : said.join("; ");
  }

  protocol(): "current" | "update" | "deploy" | "rebuild" | "tabs" {
    return this.client().protocol();
  }

  /**
   * Resolves once replication is online with nothing queued: every write has settled. Rejects with
   * the code and message replication ended by once it ends for good or closes, as no event but the
   * host's next start brings it online then ({@link Terminal}).
   */
  idle(): Promise<void> {
    const { connection } = this.client()[handle];
    return new Promise((resolve, reject) => {
      const check = () => {
        const { replication } = connection.get();
        if (replication.status === "online" && replication.sync === "idle") {
          stop();
          resolve();
          return;
        }
        const ended =
          replication.status === "closed"
            ? "closed"
            : replication.status === "error" && this.#ended !== undefined
              ? `${replication.error.code}: ${replication.error.message}`
              : undefined;
        if (ended === undefined) return;
        stop();
        reject(new Error(`replication ended before it went idle: ${ended}`));
      };
      const unsubscribe = connection.subscribe(check);
      this.#ending.push(check);
      const stop = () => {
        unsubscribe();
        this.#ending.splice(this.#ending.indexOf(check), 1);
      };
      check();
    });
  }

  /** Resolves once the client's replication state satisfies `reached`. */
  async replication(
    reached: (state: EmbeddedConnectionState["replication"]) => boolean,
  ): Promise<void> {
    await this.reach((state) => reached(state.replication));
  }

  reach(reached: (state: EmbeddedConnectionState) => boolean): Promise<EmbeddedConnectionState> {
    const client = this.client();
    return new Promise((resolve) => {
      const check = (state: EmbeddedConnectionState) => {
        if (!reached(state)) return;
        stop();
        resolve(state);
      };
      const stop = client[handle].connection.subscribe(check);
      check(client[handle].connection.get());
    });
  }

  async close(): Promise<void> {
    await this.device?.close();
    this.device = undefined;
  }

  async destroy(): Promise<void> {
    await this.close();
    await this.delete();
  }

  private async delete(): Promise<void> {
    const name = basename(this.path);
    const entries = await readdir(dirname(this.path)).catch(() => []);
    for (const entry of entries.filter((held) => held.startsWith(name))) {
      await rm(join(dirname(this.path), entry), { force: true, recursive: true });
    }
  }

  private get opened(): Threaded {
    if (this.device === undefined) throw new Error("replica is not open");
    return this.device;
  }

  private client(): EmbeddedClient {
    return this.opened.client;
  }
}
