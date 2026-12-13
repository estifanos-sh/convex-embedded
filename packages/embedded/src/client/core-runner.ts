import type { StorePort } from "../storage/port";
import type { CallRequest } from "../storage/call";
import type { Placed, RemoteTick, StoreSchema, UploadBody } from "../storage/types";
import { Writer } from "../lib/writer";
import { Signal, type Source } from "../lib/signal";
import { Answers } from "./answers";
import { Change, type Commit } from "./change";
import {
  failed,
  protocolState,
  failureState,
  pausedState,
  replicationState,
  sessionState,
  type ConnectionFrame,
} from "./connection";
import { Core, type CoreOptions } from "./core";
import { Functions } from "./described";
import { STORAGE_TABLES, Uploads } from "./file";
import type { FunctionReference } from "./functions";
import type {
  Outcome,
  Report,
  Runner,
  RunMutationOptions,
  RunOptions,
  UploadOptions,
} from "./runner";
import type { Observed } from "../../../../docs/spec/sync/peers.yaml";
import type { Device } from "../../../../docs/spec/fields/base.yaml";
import type {
  Console,
  Instance,
  Minted,
  Port,
  Reports,
  Signed,
  Traced,
} from "../../../../docs/spec/runtime/client.yaml";
import type {
  Online,
  Transition as TransitionLaw,
} from "../../../../docs/spec/queries/watches.yaml";
import type { Signal as Observable } from "../../../../docs/engineering/shape.yaml";
import type { Decoded } from "./decoded";
import type { HostedSource } from "../lib/error";
import type { Transition } from "../lib/transition";
import { Rows } from "./rows";
import type { Trace } from "./trace";
import { Watch } from "./watch";
import type { OnUpdateCallback, OnUpdateErrorCallback, StopOnUpdate } from "./watch";

interface RunnerOptions extends Omit<CoreOptions, "functions"> {
  /** {@link Instance} */
  pack: Placed;
}

/** {@link Port} {@link Online} */
type Arrival =
  | { kind: "unarrived" }
  | { kind: "asked"; provider: Promise<number> }
  | { kind: "set"; provider: number };

export class CoreRunner implements Runner {
  readonly local: Runner["local"];
  readonly trace: Trace;
  readonly changes: Source<Commit>;
  readonly connection = new Signal<ConnectionFrame>({});
  /** {@link Observable} */
  private framed = 0;
  readonly rows: Runner["rows"];
  readonly schema: Runner["schema"];
  private readonly core: Core;
  private readonly watches: Watch;
  private readonly answers: Answers;
  private readonly uploads: Uploads;
  private readonly stops: Array<() => void>;
  /** {@link Signed} */
  private arrival: Arrival = { kind: "unarrived" };
  /** {@link Reports} {@link Observed} */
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
      store.calls.faulted((span, failure) => {
        core.trace.close(core.trace.open(span, {}), failure);
      }),
      store.calls.spanned((span) => core.trace.relay(span)),
      core.trace.heard.subscribe(() => this.tell()),
      store.calls.logged((provider, logged) =>
        this.frame({ logs: [{ ...(provider === undefined ? {} : { provider }), logged }] }),
      ),
      store.calls.ended((error) => this.frame(failed(error))),
      store.remote.reported((status) =>
        this.frame({
          replication: replicationState(status),
          session: sessionState(status),
          protocol: protocolState(status),
          failure: failureState(status),
          paused: pausedState(status),
        }),
      ),
      store.remote.turned((tick) => this.turn(tick)),
      store.session.shared.subscribe((shared) => this.frame({ shared })),
      store.session.peers.subscribe((peers) => {
        if (peers !== undefined) this.frame({ peers });
      }),
      store.session.keys.subscribe((keys) => {
        if (keys !== undefined) this.frame({ keys });
      }),
      store.session.invites.subscribe((invite) => {
        if (invite !== undefined) this.frame({ invite });
      }),
    ];
  }

  /** {@link Instance} */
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

  /** {@link Instance} */
  private enter(): void {
    this.core.objects.clear();
  }

  /** {@link Console} */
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
    if (refused.length > 0) this.frame({ refused });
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

  /** {@link Reports} {@link Traced} {@link Observed} */
  private tell(): void {
    const { observers, store, core } = this;
    store.session.observe(observers.peers > 0, observers.keys > 0, core.trace.heard.get());
  }

  /** {@link Reports} */
  report(report: Report, on: boolean): Promise<void> {
    const before = this.observers.peers > 0 || this.observers.keys > 0;
    const was = this.observers[report] > 0;
    this.observers[report] = Math.max(0, this.observers[report] + (on ? 1 : -1));
    const { observers, store } = this;
    if (was !== observers[report] > 0 || before !== (observers.peers > 0 || observers.keys > 0))
      this.tell();
    else if (on && report === "peers") {
      const peers = store.session.peers.get();
      if (peers !== undefined) this.frame({ peers });
    } else if (on) {
      const keys = store.session.keys.get();
      if (keys !== undefined) this.frame({ keys });
    }
    return Promise.resolve();
  }

  /** {@link Observable} */
  private frame(frame: ConnectionFrame): void {
    this.framed += 1;
    this.connection.write({ ...frame, number: this.framed });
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

  /** {@link Port} */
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

  /** {@link Device} */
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

  /** {@link Minted} {@link TransitionLaw} */
  private async answered(
    request: () => CallRequest,
    options: RunMutationOptions,
    signal: AbortSignal | undefined,
    source?: HostedSource,
  ): Promise<unknown> {
    const { settled, took } = options;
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
        took === undefined
          ? options.taken
          : (transition) => {
              took();
              options.taken?.(transition);
            },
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

  async upload(
    url: string,
    body: UploadBody,
    options: UploadOptions = {},
  ): Promise<{ storageId: string }> {
    const contentType =
      options.contentType ?? (typeof Blob === "function" && body instanceof Blob ? body.type : "");
    const stored = await this.uploads.handle(url, body, contentType);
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
