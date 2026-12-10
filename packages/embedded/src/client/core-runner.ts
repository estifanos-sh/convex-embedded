import type { StorePort } from "../storage/port";
import type { CallRequest } from "../storage/call";
import type { Placed, RemoteTick, StoreSchema } from "../storage/types";
import { Writer } from "../lib/writer";
import { Signal, type Source } from "../lib/signal";
import { Answers } from "./answers";
import { Change, type Commit } from "./change";
import {
  failed,
  protocolState,
  failureState,
  replicationState,
  sessionState,
  type ConnectionFrame,
} from "./connection";
import { Core, type CoreOptions } from "./core";
import { Functions } from "./described";
import { STORAGE_TABLES, Uploads } from "./file";
import type { FunctionReference } from "./functions";
import type { Outcome, Report, Runner, RunMutationOptions, RunOptions } from "./runner";
import type { Observed } from "../../../../docs/spec/sync/peers.yaml";
import type { Decoded } from "./decoded";
import type { HostedSource } from "../lib/error";
import type { Transition } from "../lib/transition";
import { Rows } from "./rows";
import type { Trace } from "./trace";
import { Watch } from "./watch";
import type { Device } from "../../../../docs/spec/fields/base.yaml";
import type { OnUpdateCallback, OnUpdateErrorCallback, StopOnUpdate } from "./watch";

interface RunnerOptions extends Omit<CoreOptions, "functions"> {
  /** Where the host placed the application's installed pack. */
  pack: Placed;
}

/**
 * The runner over a store whose core runs the application's functions (`crates/kernel`): each
 * call is one input the core answers once its handler ended, wherever the core runs it, and each
 * watch is a query the core runs and answers, online from the deployment's copy of what it reads;
 * what stays here is the devtools' window into the store.
 */
type Arrival =
  | { kind: "unarrived" }
  | { kind: "asked"; provider: Promise<number> }
  | { kind: "set"; provider: number };

export class CoreRunner implements Runner {
  readonly local: Runner["local"];
  readonly trace: Trace;
  readonly changes: Source<Commit>;
  readonly connection = new Signal<ConnectionFrame>({});
  readonly rows: Runner["rows"];
  readonly schema: Runner["schema"];
  private readonly core: Core;
  private readonly watches: Watch;
  private readonly answers: Answers;
  private readonly uploads: Uploads;
  private readonly stops: Array<() => void>;
  /**
   * The provider the core numbered for this runner's own client, at its first `set`: a leader's
   * runners each arrive their own and name it in `options.provider` instead.
   */
  private arrival: Arrival = { kind: "unarrived" };
  /** How many readers observe each report ({@link Observed}). */
  private readonly observers: Record<Report, number> = { peers: 0, keys: 0 };

  private constructor(
    private readonly store: StorePort,
    functions: Functions,
    schema: () => Promise<StoreSchema>,
    options: Omit<CoreOptions, "functions">,
  ) {
    const core = new Core(store, schema, { ...options, functions });
    this.core = core;
    this.trace = core.trace;
    this.local = { configured: functions.local };
    this.answers = new Answers(core);
    this.uploads = new Uploads(core);
    this.watches = new Watch(core, this.answers, (ref, detached, options) =>
      this.request("query", ref, detached, options),
    );
    this.changes = this.watches.changes;
    const rows = new Rows(core, this.watches, this.answers);
    this.rows = {
      read: (table, cursor) => rows.read(table, cursor),
      write: (table, id, fields, options) =>
        rows.write(table, id, fields, core.stand(options?.provider ?? this.made)),
      delete: (table, id, options) =>
        rows.delete(table, id, core.stand(options?.provider ?? this.made)),
      clear: () => rows.clear(),
    };
    this.schema = { read: async () => [...(await core.layout).schemas.values()] };
    this.stops = [
      store.calls.entered(() => this.enter()),
      store.calls.faulted((span, error) => {
        core.trace.close(core.trace.open(span, {}), error);
      }),
      store.calls.spanned((span) => core.trace.relay(span)),
      core.trace.heard.subscribe(() => this.tell()),
      store.calls.logged((provider, logged) =>
        this.connection.write({
          logs: [{ ...(provider === undefined ? {} : { provider }), logged }],
        }),
      ),
      store.calls.ended((error) => this.connection.write(failed(error))),
      store.remote.reported((status) =>
        this.connection.write({
          replication: replicationState(status),
          session: sessionState(status),
          protocol: protocolState(status),
          failure: failureState(status),
        }),
      ),
      store.remote.turned((tick) => this.turn(tick)),
      store.session.shared.subscribe((shared) => this.connection.write({ shared })),
      store.session.peers.subscribe((peers) => {
        if (peers !== undefined) this.connection.write({ peers });
      }),
      store.session.keys.subscribe((keys) => {
        if (keys !== undefined) this.connection.write({ keys });
      }),
      store.session.invites.subscribe((invite) => {
        if (invite !== undefined) this.connection.write({ invite });
      }),
    ];
  }

  /** Installs the application's pack in the store's core and reads the functions it registers. */
  static async open(
    store: StorePort,
    schema: () => Promise<StoreSchema>,
    options: RunnerOptions,
  ): Promise<CoreRunner> {
    const { pack, ...rest } = options;
    await store.functions.install(pack);
    const runner = new CoreRunner(store, new Functions(await store.functions.read()), schema, rest);
    store.schedule.run(runner.core.remoteEnabled);
    runner.enter();
    runner.tell();
    return runner;
  }

  /**
   * The store stands in another partition: what the runtime scoped to the partition it left is
   * let go, and every watch, which the core runs again, reads against this one.
   */
  private enter(): void {
    this.core.objects.clear();
  }

  /** A replication turn: the writes it settled refused reach every client. */
  private turn(tick: RemoteTick): void {
    const refused = tick.events.flatMap((event) =>
      event.kind === "settlement" && event.settlement.outcome === "rejected"
        ? [
            {
              mutationId: event.settlement.mutationId,
              functionName: event.settlement.functionName,
              code: event.settlement.cause?.code ?? event.settlement.code,
              message: event.settlement.cause?.message ?? event.settlement.code,
            },
          ]
        : [],
    );
    if (refused.length > 0) this.connection.write({ refused });
  }

  readonly identity: Runner["identity"] = {
    read: () => this.partition().read(),
    set: async (source) => {
      const { arrival } = this;
      const provider =
        arrival.kind === "set"
          ? arrival.provider
          : await (arrival.kind === "asked" ? arrival.provider : this.arrive());
      await this.partition().set(provider, source, true);
      this.arrival = { kind: "set", provider };
    },
  };

  private arrive(): Promise<number> {
    const provider = this.partition().arrive(this.core.remoteEnabled);
    const arrival: Arrival = { kind: "asked", provider };
    this.arrival = arrival;
    provider.catch(() => {
      if (this.arrival === arrival) this.arrival = { kind: "unarrived" };
    });
    return provider;
  }

  private get made(): number | undefined {
    return this.arrival.kind === "set" ? this.arrival.provider : undefined;
  }

  flush(): Promise<void> {
    return this.store.flush();
  }

  share(open: boolean): Promise<void> {
    return this.store.session.share(open);
  }

  /** What the core's host observes: each report while it has a reader, and its spans while anything receives them ({@link Observed}). */
  private tell(): void {
    const { observers, store, core } = this;
    store.session.observe(observers.peers > 0, observers.keys > 0, core.trace.heard.get());
  }

  /** The core is told only when a report gains its first reader or loses its last. */
  report(report: Report, on: boolean): Promise<void> {
    const before = this.observers.peers > 0 || this.observers.keys > 0;
    const was = this.observers[report] > 0;
    this.observers[report] = Math.max(0, this.observers[report] + (on ? 1 : -1));
    const { observers, store } = this;
    if (was !== observers[report] > 0 || before !== (observers.peers > 0 || observers.keys > 0))
      this.tell();
    else if (on && report === "peers") {
      const peers = store.session.peers.get();
      if (peers !== undefined) this.connection.write({ peers });
    } else if (on) {
      const keys = store.session.keys.get();
      if (keys !== undefined) this.connection.write({ keys });
    }
    return Promise.resolve();
  }

  close(): void {
    for (const stop of this.stops) stop();
  }

  private partition(): StorePort["identity"] {
    return this.store.identity;
  }

  hosted(name: string): boolean {
    return this.core.functions.hosted(name);
  }

  /** The request a call of `ref` is: its arguments' encoding, and what the store must stand as. */
  private request(
    kind: CallRequest["kind"],
    ref: FunctionReference,
    args: Record<string, unknown>,
    options: RunOptions & Partial<RunMutationOptions>,
  ): CallRequest {
    const name = Functions.address(ref);
    const request: CallRequest = {
      kind,
      name,
      args: Writer.encode((out) => out.value(args)),
      stand: this.core.stand(options.provider ?? this.made),
      ...(options.allowInternal === true ? { internal: true } : {}),
    };
    if (kind === "mutation" && options.mutationId !== undefined && options.receipt !== undefined)
      request.replay = { mutationId: options.mutationId, owner: options.receipt };
    if (options.job !== undefined) request.job = options.job;
    const landed = options.provider === undefined ? this.store.calls.handed : options.landed;
    if (kind === "mutation" && landed !== undefined) request.landed = landed;
    return request;
  }

  /** {@link Device}: the answer's landing is the one the caller's next mutation names. */
  query(ref: FunctionReference, args = {}, options: RunOptions = {}): Promise<unknown> {
    return this.answered(() => this.request("query", ref, args, options), options, options.signal);
  }

  async mutation(
    ref: FunctionReference,
    args = {},
    options: RunMutationOptions = {},
  ): Promise<unknown> {
    try {
      return await this.answered(
        () => this.request("mutation", ref, args, options),
        options,
        undefined,
        "M",
      );
    } finally {
      this.watches.changes.write({ change: new Change(), source: "local" });
    }
  }

  action(ref: FunctionReference, args = {}, options: RunOptions = {}): Promise<unknown> {
    return this.answered(
      () => this.request("action", ref, args, options),
      options,
      options.signal,
      "A",
    );
  }

  /**
   * The value the call `request` builds returned, its file URLs swapped. `options.settled` hears
   * its outcome once: in the transition of the turn that told its answer when its value names no
   * file, so it reaches a page with that turn's answers, else once its URLs are swapped.
   */
  private async answered(
    request: () => CallRequest,
    options: RunMutationOptions,
    signal: AbortSignal | undefined,
    source?: HostedSource,
  ): Promise<unknown> {
    const { settled } = options;
    let decoded: Decoded | undefined;
    let heard = false;
    const hear = (outcome: Outcome, transition?: Transition) => {
      if (heard) return;
      heard = true;
      settled?.(outcome, transition);
    };
    try {
      const answer = await this.store.calls.call(
        request(),
        signal,
        (told, transition) => {
          if (told.kind !== "failed") options.landing?.(transition);
          if (settled === undefined) return;
          try {
            decoded = this.answers.plain(told, source);
          } catch (error) {
            hear({ error }, transition);
            return;
          }
          if (decoded.spots.length === 0) hear({ value: decoded.value }, transition);
        },
        options.taken,
      );
      decoded ??= this.answers.plain(answer, source);
      const value =
        decoded.spots.length === 0 ? decoded.value : await this.answers.swapped(decoded, true);
      hear({ value });
      return value;
    } catch (error) {
      hear({ error });
      throw error;
    }
  }

  async upload(url: string, blob: Blob, _options: RunOptions = {}): Promise<{ storageId: string }> {
    const stored = await this.uploads.handle(url, blob, blob.type);
    this.watches.invalidate(Change.wholesale(STORAGE_TABLES));
    return stored;
  }

  watch(
    ref: FunctionReference,
    args: Record<string, unknown>,
    callback: OnUpdateCallback,
    onError?: OnUpdateErrorCallback,
    options?: RunOptions,
  ): StopOnUpdate {
    const provider = options?.provider ?? this.made;
    return this.watches.open(ref, args, callback, onError, {
      ...options,
      ...(provider === undefined ? {} : { provider }),
    });
  }
}
