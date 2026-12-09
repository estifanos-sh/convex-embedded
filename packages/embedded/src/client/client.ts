import { Value as RuntimeValue } from "./value";
import type { Value } from "convex/values";
import type {
  ArgsAndOptions,
  FunctionArgs,
  FunctionReference,
  FunctionReference_future,
  FunctionReturnType,
  OptionalRestArgs,
} from "convex/server";
import type {
  AuthTokenFetcher,
  BaseConvexClientOptions,
  ConnectionState,
  OptimisticUpdate,
  QueryOptions,
} from "convex/browser";
import type { ConvexReactClient, MutationOptions, Watch, WatchQueryOptions } from "convex/react";
import type { FunctionReference as RuntimeReference } from "./functions";
import { functionName } from "./service";
import type { Report, Runner } from "./runner";
import type { KeysReport } from "../storage/call";
import type { AuthSource } from "../storage/types";
import type { StopOnUpdate } from "./watch";
import type { Transition } from "../lib/transition";
import { Queries, type QuerySource } from "./queries";
import { Claims } from "./claims";
import { Update, type Unsubscribe } from "./update";
import type { QueryWatch } from "./query-watch";
import { Lines } from "./lines";
import { Logger, type ConvexLogger } from "./logger";
import {
  EMBEDDED_LOCAL_REFERENCE,
  LOCAL_UNCONFIGURED_ERROR,
  Registration,
} from "../local/registration";
import {
  EmbeddedClosedError,
  EmbeddedInvalidArgumentError,
  EmbeddedInvariantError,
  EmbeddedUnsupportedError,
  EmbeddedOfflineError,
  reportListenerError,
  StoreHeldError,
} from "../lib/error";
import { DeploymentUrl } from "../lib/deployment";
import { handle } from "./handle";
import { OtelMirror, type OpenTelemetry } from "./otel";
import { Signal, type Source } from "../lib/signal";
import {
  connectionError,
  IDLE_SESSION,
  type ConnectionFrame,
  type EmbeddedConnectionError,
  type EmbeddedConnectionState,
  peerRooms,
  type PeerRoom,
  type ProtocolState,
  type SessionState,
} from "./connection";
import type { Peers, Shared } from "../storage/peer";
import type { Observed } from "../../../../docs/spec/sync/peers.yaml";
import { Trace, type Attributes, type Live, type Span, type SpanEvent } from "./trace";
import { KEYS } from "../runtime/keys";
import { Invites } from "./invites";
import { Subscription } from "../lib/subscription";
import { UnsavedPrompt } from "./unsaved";
import type { Experimental } from "../../../../docs/spec/queries/pagination.yaml";
import type { Online } from "../../../../docs/spec/queries/watches.yaml";
import type { Device } from "../../../../docs/spec/mutations/optimistic.yaml";
import type { Stranded } from "../../../../docs/spec/runtime/tabs.yaml";
import type { Logged } from "../../../../docs/spec/mutations/settlement.yaml";
import type { Failed, Protocol } from "../../../../docs/spec/sync/status.yaml";
import type { Waits } from "../../../../docs/spec/storage/opfs.md";
import type { Inflight } from "../../../../docs/spec/sync/status.yaml";
import type { Manifest } from "../../../../docs/spec/fields/disclosure.yaml";
import type { Clear } from "../../../../docs/spec/sync/auth/partitions.yaml";
import type { Client } from "../../../../docs/spec/storage/lifecycle.yaml";
import type { Recorded } from "../../../../docs/spec/fields/sealed.yaml";

/** The `_embedded/keys` mutation whose answer's token names the invite this client presents. */
const INVITE = `${KEYS}:invite`;

/**
 * One traced unit of client or runtime work.
 *
 * @remarks A span reaches `trace.subscribe` listeners twice: when it opens, without `end`, and
 * again when it closes with its final attributes, events, and error.
 */
export type EmbeddedSpan = Span;

/** A timed point inside an {@link EmbeddedSpan}. */
export type EmbeddedSpanEvent = SpanEvent;

/** Span attributes: primitives and homogeneous primitive arrays, as OpenTelemetry admits them. */
export type EmbeddedSpanAttributes = Attributes;

export type { Watch };

/** @internal */
export interface ConvexEmbeddedRemoteOptions {
  /** Value sent in the Convex-Client request header. */
  convexClientHeader?: string;
  url: string;
}

/**
 * A runner another owner built: the client opens it, closes it with the client, and, after a failed
 * open, asks it to reset the local store before opening again.
 * @internal
 */
export interface EmbeddedRunner extends Runner {
  open?(): Promise<void>;
  reset?(): Promise<void>;
  /** Fires on an event after which an open that failed may succeed if asked again. */
  readonly woken?: Source<void>;
  /** Whether it failed on store files an ended worker held, which a later open may find closed. */
  readonly held?: boolean;
  forgo?(): void;
}

/** @internal */
export interface EmbeddedClientOptions {
  /** Convex's client options, as the application passed them to its host's client. */
  convex?: ConvexOptions;
  /** The application's `@opentelemetry/api` module; every span is mirrored into its tracer. */
  otel?: OpenTelemetry;
  hosted?: ConvexEmbeddedRemoteOptions;
  runner?: EmbeddedRunner;
}

/** A launched runtime: the runner the client calls, and how its owner lets go of it. @internal */
export interface ClientState {
  close: () => Promise<void>;
  /**
   * Lets go of the store before a reset deletes it: a runner another owner built is only no
   * longer listened to, and a store the client opened is closed.
   */
  release: () => Promise<void>;
  runner: Runner;
}

type FunctionKind = "query" | "mutation" | "action";
/** A reference to a function of `Kind`, either kind Convex's client takes. */
type Ref<Kind extends FunctionKind> = FunctionReference<Kind> | FunctionReference_future<Kind>;
type QueryReference = Ref<"query">;

/**
 * Convex's client options a device's client cannot honour, each with why: the replication
 * session's socket is opened by the host where the store runs (a page's worker, Node's and Bun's
 * worker thread, the native host), and its tokens are read by the core, which waits on events
 * and keeps no clock for a token (Principle 3).
 */
const REFUSED = {
  webSocketConstructor:
    "the replication socket is opened where the store runs, which a socket made here cannot reach",
  onServerDisconnectError: "the replication session reports its socket's end in its status",
  reportDebugInfoToConvex: "the replication session sends no debug metrics",
  authRefreshTokenLeewaySeconds:
    "the core fetches a token when the deployment asks for one, never on a clock",
  expectAuth: "calls wait for the identity the core admits, not for a first token",
  initialAuthTokenReuse: "the core fetches a token for every connection it authenticates",
} as const satisfies Partial<Record<keyof BaseConvexClientOptions, string>>;

/**
 * Convex's client options the device's client takes: those a device cannot honour are not in the
 * type, and a caller that passes one anyway is refused at construction.
 */
export type ConvexOptions = Omit<BaseConvexClientOptions, keyof typeof REFUSED>;

/**
 * The platform-neutral Convex Embedded client, a drop-in for Convex's `ConvexReactClient`:
 * `ConvexProvider`, the `convex/react` hooks and `ConvexQueryClient` take it as they take
 * Convex's, and every call runs over this client's device runtime and its replication session.
 *
 * Platform entrypoints provide the durable store or the runner over it. A call made before
 * `open()` opens the client, as Convex's client connects on first use; every call after `close()`
 * but `flush()` throws `EMBEDDED_CLOSED`. See `/guide/client`.
 */
// The merge declares this class a `ConvexReactClient`, whose private fields make that type
// nominal; the class implements every public member Convex's declares.
// oxlint-disable-next-line typescript/no-unsafe-declaration-merging
export interface EmbeddedClient extends ConvexReactClient {}
// oxlint-disable-next-line typescript/no-unsafe-declaration-merging
export class EmbeddedClient implements QuerySource {
  private life: Life = { kind: "unopened" };
  // Mutations accepted while open and not yet settled locally or handed to the deployment;
  // `close` lets them commit before the store goes.
  private readonly inflight = new Set<Promise<void>>();
  private readonly watches = new Set<QueryWatch>();
  protected readonly settings: EmbeddedClientOptions;
  protected readonly hosted: ConvexEmbeddedRemoteOptions | undefined;
  /**
   * What the application last set the token provider to read from, none for `clearAuth`; unset
   * until it first calls either, when the client runs as the identity the store last accepted.
   */
  private installed: { source: AuthSource | undefined } | undefined;
  /**
   * The source whose `onChange` the core's reports reach: one the runner has taken. A report the
   * core made before it took the source belongs to the one it replaced, and is dropped.
   */
  private reporting: AuthSource | undefined;
  /** The runner has been handed every install up to the latest. */
  private installing: Promise<void> = Promise.resolve();
  private readonly state = new Signal<EmbeddedConnectionState>(
    Object.freeze({
      local: Object.freeze({ status: "idle" } as const),
      replication: Object.freeze({ status: "disabled" } as const),
      session: IDLE_SESSION,
      protocol: "current",
      failure: null,
    }),
    true,
  );
  /** Convex's view of the connection, written whenever one of its facts moves. */
  private readonly convex = new Signal<ConnectionState>(convexState(IDLE_SESSION), true);
  private readonly shared = new Signal<Shared>({ open: false, links: 0 });
  /** The observed reports, as the runner last framed them ({@link Observed}). */
  private readonly reported = new Signal<Peers | undefined>(undefined);
  private readonly rooms = new Signal<readonly PeerRoom[] | undefined>(undefined);
  private readonly keys = new Signal<KeysReport | undefined>(undefined);
  /** The invite links this client's own calls minted, which the host's share presents. */
  private readonly invites = new Invites();
  private readonly observers: Record<Report, number> = { peers: 0, keys: 0 };
  private readonly protocolState = new Signal<ProtocolState>("current", true);
  private readonly failureState = new Signal<EmbeddedConnectionError | null>(null, true);
  /** The token the provider set now last returned, as `getAuth` reads it. */
  private held: string | undefined;
  private readonly queries = new Queries(this);
  private readonly unsaved: UnsavedPrompt;
  private readonly log: ConvexLogger;
  private readonly lines: Lines;
  private restart: Restart = { kind: "idle" };
  /**
   * The client's own spans and every runtime span published through it. The runner's spans are
   * forwarded only while this trace has a listener: a worker runtime posts each span it produces
   * while observed, so an unwatched client must leave its runner unobserved.
   */
  protected readonly tracer: Trace = new Trace("client", {
    observe: (observed) => this.forward(observed),
  });
  private forwarding: { runner: EmbeddedRunner; stop: (() => void) | undefined } | undefined;
  /** The fields the runner's schema seals, which an answer's size is never recorded beside. */
  private seals: { runner: Runner; fields: Promise<ReadonlySet<string>> } | undefined;

  /**
   * Observes every diagnostic span this client and its runtime produce: each span reaches a
   * listener when it opens and again when it closes. A runtime in a worker posts its spans only
   * while at least one listener is subscribed. Returns the unsubscriber.
   */
  readonly trace: { subscribe(listener: (span: Span) => void): () => void } = {
    subscribe: (listener) => this.tracer.subscribe(listener),
  };

  /**
   * Sets the token provider calls and the replication session authenticate with, as Convex's
   * `setAuth`: the core reads its token, admits the identity it names and reports `onChange`
   * once; every call and watch made after waits for that. The core fetches a token when the
   * deployment asks for one and never pauses the session to refresh one, so `onRefreshChange` is
   * never told it is refreshing.
   *
   * A token naming the user the store already holds is admitted offline at once; any other waits
   * for the deployment. `onChange` is `true` once an identity is admitted, `false` when the
   * provider names no one or the deployment refuses its token. Each identity has its own partition
   * of the store, so switching users leaves the other user's rows and unsent writes in place.
   *
   * @throws {@link EmbeddedError} `EMBEDDED_CLOSED` after `close()`.
   */
  setAuth(
    fetchToken: AuthTokenFetcher,
    onChange?: (isAuthenticated: boolean) => void,
    _onRefreshChange?: (isRefreshing: boolean) => void,
  ): void {
    this.ensureNotClosed();
    this.install(fetchToken, onChange);
  }

  /**
   * Clears the token provider, as Convex's `clearAuth`: the client signs out at once, without
   * waiting for the deployment, and calls run unauthenticated after it. `onChange` is not called.
   */
  clearAuth(): void {
    this.ensureNotClosed();
    this.install(undefined, undefined);
  }

  /**
   * The token the provider last returned and its claims, as `ConvexClient.getAuth`; `undefined`
   * until the core has fetched one for the provider set now, and after `clearAuth`, a provider that
   * returned no token, or a token the deployment refused. The claims are read from the token without
   * verifying it, as Convex's are.
   */
  getAuth(): { token: string; decoded: Record<string, unknown> } | undefined {
    const token = this.held;
    return token === undefined ? undefined : { token, decoded: Claims.decode(token) ?? {} };
  }

  /**
   * Convex's `ConnectionState` of this client: the replication session's socket as the core
   * reports it, with every write the device committed and has not yet settled with the
   * deployment counted as a mutation in flight from its commit ({@link Inflight}).
   */
  connectionState(): ConnectionState {
    return this.convex.get();
  }

  /**
   * Calls `cb` with the next `ConnectionState` each time one of its facts moves, as Convex's.
   *
   * @returns The unsubscriber; after `close()` a no-op that subscribes nothing.
   */
  subscribeToConnectionState(cb: (connectionState: ConnectionState) => void): () => void {
    return this.ended ? () => undefined : this.convex.subscribe(cb);
  }

  /** Whether the deployment speaks this build's wire contract ({@link Protocol}). */
  protocol(): ProtocolState {
    return this.protocolState.get();
  }

  /** Calls `cb` with each next {@link ProtocolState}; returns the unsubscriber. */
  subscribeToProtocol(cb: (protocol: ProtocolState) => void): () => void {
    return this.ended ? () => undefined : this.protocolState.subscribe(cb);
  }

  /**
   * The failure replication ended by, or `null`: its typed code (`EMBEDDED_INVARIANT` for a fault
   * of the driver's own, `EMBEDDED_REPLICATION` for an answer of the deployment's the device cannot
   * take) and its words. It holds until the event that starts replication again, the network
   * coming back up or the host's next start ({@link Failed}); `connectionState()` keeps Convex's
   * shape, and local reads and writes go on meanwhile.
   */
  failure(): EmbeddedConnectionError | null {
    return this.failureState.get();
  }

  /** Calls `cb` with each next {@link failure}; returns the unsubscriber. */
  subscribeToFailure(cb: (failure: EmbeddedConnectionError | null) => void): () => void {
    return this.ended ? () => undefined : this.failureState.subscribe(cb);
  }

  /**
   * The rooms this device is seated in and how far each member's edits have reached it
   * ({@link Observed}), `undefined` until the core first reports them: the core reports them only
   * while a listener of {@link subscribeToPeers} is subscribed.
   */
  peers(): readonly PeerRoom[] | undefined {
    return this.rooms.get();
  }

  /** Calls `cb` with each next {@link peers}; returns the unsubscriber. */
  subscribeToPeers(cb: (peers: readonly PeerRoom[] | undefined) => void): () => void {
    return this.ended ? () => undefined : this.observe("peers", this.rooms.subscribe(cb));
  }

  /** The deployment's URL; a device-only client has none and refuses `EMBEDDED_OFFLINE`. */
  get url(): string {
    if (this.hosted === undefined) throw new EmbeddedOfflineError();
    return this.hosted.url;
  }

  /** The logger the client's `logger` and `verbose` options name, as Convex's client resolves it. */
  get logger(): ConvexLogger {
    return this.log;
  }

  /**
   * What only the package's own adapters reach: the upload path, the device's own connection
   * state, and the store as the devtools panel sees it. Every store read and write waits for the
   * local runtime to be ready, so a panel mounted before `client.open()` settles once it does.
   */
  readonly [handle] = {
    connection: {
      get: (): EmbeddedConnectionState => this.state.get(),
      subscribe: (listener: (state: EmbeddedConnectionState) => void): (() => void) =>
        this.ended ? () => undefined : this.state.subscribe(listener),
    },
    upload: (url: string, blob: Blob): Promise<{ storageId: string }> => this.upload(url, blob),
    store: {
      schema: () => this.ready((runner) => runner.schema.read()),
      rows: (table: string, cursor: string | null) =>
        this.ready(async (runner) => runner.rows.read(table, cursor)),
      write: (table: string, id: string, fields: Record<string, unknown>) =>
        this.ready(async (runner) => runner.rows.write(table, id, fields)),
      remove: (table: string, id: string) =>
        this.ready(async (runner) => runner.rows.delete(table, id)),
      clear: () => this.clear(),
    },
    session: {
      share: (open: boolean): Promise<void> => this.ready((runner) => runner.share(open)),
      get: (): Shared => this.shared.get(),
      subscribe: (listener: (shared: Shared) => void): (() => void) =>
        this.shared.subscribe(listener),
    },
    /**
     * The `peers` and `keys` reports, `undefined` until the core first sends one: the core walks
     * a report only while a listener here is subscribed to it ({@link Observed}).
     */
    peers: {
      get: (): Peers | undefined => this.reported.get(),
      subscribe: (listener: (peers: Peers | undefined) => void): (() => void) =>
        this.observe("peers", this.reported.subscribe(listener)),
    },
    keys: {
      get: (): KeysReport | undefined => this.keys.get(),
      subscribe: (listener: (keys: KeysReport | undefined) => void): (() => void) =>
        this.observe("keys", this.keys.subscribe(listener)),
    },
    /**
     * Each invite link the host's share is handed, a secret as the codes are: a platform with a
     * share sheet presents it, and on Node and Bun, which have none, this is where it goes.
     */
    invites: {
      get: (): string | undefined => this.invites.links.get(),
      subscribe: (listener: (link: string | undefined) => void): (() => void) =>
        this.invites.links.subscribe(listener),
    },
  };

  /**
   * A listener of `report` subscribed, which `stop` unsubscribes: the runner is told when the
   * report gains its first listener here and when it loses its last.
   */
  private observe(report: Report, stop: () => void): () => void {
    if (this.ended) {
      stop();
      return () => undefined;
    }
    const tell = (on: boolean) =>
      void this.ready((runner) => runner.report(report, on)).catch(() => undefined);
    if (this.observers[report]++ === 0) tell(true);
    return new Subscription(() => {
      stop();
      if (--this.observers[report] === 0) tell(false);
    }).stop;
  }

  private async ready<T>(call: (runner: Runner) => Promise<T>): Promise<T> {
    const { state } = this;
    let { status } = state.get().local;
    if (status !== "ready" && status !== "closed") {
      status = await new Promise((resolve) => {
        const stop = state.subscribe(({ local }) => {
          if (local.status !== "ready" && local.status !== "closed") return;
          stop();
          resolve(local.status);
        });
      });
    }
    if (status === "closed") throw new EmbeddedClosedError();
    return call(await this.runner());
  }

  constructor(options: EmbeddedClientOptions) {
    const convex = options.convex ?? {};
    for (const [option, why] of Object.entries(REFUSED)) {
      const given: unknown = Reflect.get(convex, option);
      if (given !== undefined && given !== false)
        throw new EmbeddedUnsupportedError(`Convex's \`${option}\` option is unsupported: ${why}.`);
    }
    if (options.hosted !== undefined && convex.skipConvexDeploymentUrlCheck !== true)
      DeploymentUrl.decode(options.hosted.url);
    this.log = Logger.resolve(convex);
    this.lines = new Lines(this.log);
    this.unsaved = new UnsavedPrompt(
      convex.unsavedChangesWarning,
      () => this.inflight.size > 0 || this.convex.get().inflightMutations > 0,
    );
    this.settings = options;
    this.hosted = options.hosted;
    this.state.subscribe(() => this.converge());
    options.runner?.woken?.subscribe(() => this.revive());
    if (options.otel) {
      const mirror = new OtelMirror(options.otel);
      this.tracer.subscribe((span) => mirror.span(span));
    }
  }

  /**
   * Opens the local runtime and, when configured, starts hosted replication. Calling it is
   * optional: the first call or watch opens the client. Repeated calls share one open.
   *
   * @returns Resolves after durable storage and the local runtime are ready, before replication
   * has connected: a device opens offline.
   * @throws {@link EmbeddedError} `EMBEDDED_STORE_INCOMPATIBLE` when the store holds an outbox this
   * version cannot read (recover with {@link EmbeddedClient.reset}); `EMBEDDED_UNSUPPORTED` in a
   * browser without OPFS; `EMBEDDED_STORAGE` or `EMBEDDED_RUNTIME` when the store or runtime cannot
   * start; `EMBEDDED_CLOSED` after `close()`.
   */
  open(): Promise<void> {
    return this.start();
  }

  private async start(): Promise<void> {
    if (this.ended) throw new EmbeddedClosedError();
    if (this.opened) {
      await this.started;
      return;
    }
    const started = Promise.resolve().then(() => {
      if (this.ended) throw new EmbeddedClosedError();
      return this.launch();
    });
    this.life = { kind: "open", started };
    this.apply({
      local: { status: "unopened" },
      replication: this.hosted === undefined ? { status: "disabled" } : { status: "unopened" },
    });
    void started.then(
      () => this.apply(this.readyFrame),
      (error) => this.failLocalStart(error),
    );
    await started;
  }

  private get ended(): boolean {
    return this.life.kind === "fenced" || this.life.kind === "closed";
  }

  private get launched(): Promise<ClientState> | undefined {
    const { life } = this;
    return life.kind === "open" || life.kind === "fenced" ? life.started : undefined;
  }

  private get opened(): boolean {
    return this.launched !== undefined;
  }

  private get started(): Promise<ClientState> {
    const { launched } = this;
    if (launched === undefined)
      throw new EmbeddedInvariantError("the client's runtime was read before it opened");
    return launched;
  }

  private get resetting(): Promise<void> | undefined {
    return this.restart.kind === "idle" ? undefined : this.restart.done.catch(() => undefined);
  }

  /**
   * Runs a query in the core, which answers the device's from the store and the deployment's with
   * its subscription's first result; a collaborative field it reads that the device holds only as
   * a manifest is waited for while the deployment is reachable ({@link Manifest}).
   *
   * @typeParam Query Query reference or public local query declaration.
   * @param query Callable query reference.
   * @param args Query arguments when required by `query`.
   * @returns The query's result. A replicated or local query answers from the store; while the
   * session is online a replicated one first waits until the deployment's copy of what it reads has
   * landed. A plain Convex query waits for the deployment's answer.
   * @throws {@link EmbeddedError} `EMBEDDED_OFFLINE` for a plain Convex query on a client with no
   * `url`; `EMBEDDED_UNHELD` when, offline, it reads a collaborative field the device holds
   * only as a manifest, or a file a held row names whose bytes have not arrived; `EMBEDDED_CLOSED`
   * after `close()`. The handler's own errors are rethrown as Convex's client rethrows them.
   */
  query<Query extends Ref<"query">>(
    query: Query,
    ...args: OptionalRestArgs<Query>
  ): Promise<FunctionReturnType<Query>>;
  async query(query: QueryReference, ...args: [Record<string, Value>?]): Promise<unknown> {
    const runner = await this.runner();
    const target = reference(query, runner.local.configured);
    const name = functionName(target);
    const checked = this.args(args[0]);
    return await this.record(
      "query",
      name,
      checked,
      async () => runner.query(target, checked),
      runner,
    );
  }

  /**
   * Runs a mutation in the core: the device's commits locally, the deployment's is sent on the
   * replication session.
   *
   * A replicated or local mutation resolves once it has committed to the store, online or offline,
   * with its record to push in the same transaction: it survives a reload or a killed process, and
   * a power cut once a later {@link EmbeddedClient.flush} resolves. The deployment's run of a
   * replicated one settles later; a refusal there (`EMBEDDED_REJECTED`, `EMBEDDED_INADMISSIBLE`,
   * `EMBEDDED_REPLAY_RECLAIMED`) does not reject this call: it is logged through `logger` and kept
   * as a `rejected` revision (`/features/revisions`). A plain Convex mutation waits in memory for
   * the session, is sent once, and resolves with the deployment's result, as Convex's; its
   * `optimisticUpdate` applies, while a replicated or local one's is not run.
   *
   * @typeParam Mutation Mutation reference or public local mutation declaration.
   * @param mutation Callable mutation reference.
   * @param args Mutation arguments when required by `mutation`.
   * @returns The mutation's result after local commit or hosted completion.
   * @throws {@link EmbeddedError} `EMBEDDED_INADMISSIBLE` when a replicated write would cross a
   * Convex limit or a record's bound (nothing is written); `EMBEDDED_UNHELD` when it writes
   * a collaborative field not yet on the device; `EMBEDDED_OFFLINE` for a plain Convex mutation on
   * a client with no `url`; `EMBEDDED_HOSTED_INDETERMINATE` when the client closes after a socket
   * took a plain Convex mutation and before its answer; `EMBEDDED_CLOSED` after `close()`, or when
   * it closes before one was sent.
   */
  mutation<Mutation extends Ref<"mutation">>(
    mutation: Mutation,
    ...argsAndOptions: ArgsAndOptions<Mutation, MutationOptions<FunctionArgs<Mutation>>>
  ): Promise<FunctionReturnType<Mutation>>;
  async mutation(
    mutation: Ref<"mutation">,
    ...argsAndOptions: [Record<string, Value>?, MutationOptions<Record<string, Value>>?]
  ): Promise<unknown> {
    const [args, options] = argsAndOptions;
    let settle!: () => void;
    const settled = new Promise<void>((resolve) => {
      settle = resolve;
    });
    this.inflight.add(settled);
    try {
      return await this.mutate(mutation, args, options?.optimisticUpdate, settle);
    } finally {
      settle();
      this.inflight.delete(settled);
    }
  }

  /**
   * A mutation the deployment runs lays its optimistic update over the client's queries until it
   * returns, as Convex's client does; one the device commits answers its watches with the commit
   * itself, so its update is not run ({@link Device}).
   */
  private async mutate(
    mutation: Ref<"mutation">,
    arg: Record<string, Value> | undefined,
    optimisticUpdate: OptimisticUpdate<Record<string, Value>> | undefined,
    handedOff: () => void,
  ): Promise<unknown> {
    const runner = this.writer() ?? (await this.runner());
    const target = reference(mutation, runner.local.configured);
    const name = functionName(target);
    const checked = this.args(arg);
    const invite = name === INVITE;
    if (invite) this.invites.ask();
    let result: unknown;
    try {
      result = await this.record(
        "mutation",
        name,
        checked,
        async (live) => {
          const answered = runner.mutation(target, checked, { parent: live.id });
          answered.catch(() => undefined);
          if ((runner.hosted(name) ?? (await this.runner()).hosted(name)) !== true)
            return await answered;
          handedOff();
          const lift =
            optimisticUpdate === undefined
              ? undefined
              : this.queries.apply(optimisticUpdate, arg ?? {});
          try {
            return await answered;
          } finally {
            lift?.();
          }
        },
        runner,
      );
      return result;
    } finally {
      if (invite) this.invites.answer(result);
    }
  }

  /**
   * Executes a local action on the device, otherwise a Convex action on the hosted deployment,
   * sent once on the core's replication session as Convex's client sends it.
   *
   * @typeParam Action Hosted action reference or public local action declaration.
   * @param action Callable action reference.
   * @param args Action arguments when required by `action`.
   * @returns The action's result. A local action runs online or offline; a hosted one is never
   * queued.
   * @throws {@link EmbeddedError} `EMBEDDED_OFFLINE` when a hosted action has no deployment, or
   * none reachable, to run on; `EMBEDDED_HOSTED_INDETERMINATE` when the client closes after a
   * socket took it and before its answer; `EMBEDDED_CLOSED` after `close()`, or when it closes
   * before one was sent.
   */
  action<Action extends Ref<"action">>(
    action: Action,
    ...args: OptionalRestArgs<Action>
  ): Promise<FunctionReturnType<Action>>;
  async action(action: Ref<"action">, ...args: [Record<string, Value>?]): Promise<unknown> {
    const runner = await this.runner();
    const target = reference(action, runner.local.configured);
    const name = functionName(target);
    const checked = this.args(args[0]);
    return await this.record(
      "action",
      name,
      checked,
      async () => runner.action(target, checked),
      runner,
    );
  }

  /** Stores a blob behind a local upload URL a mutation minted with `generateUploadUrl`. */
  private async upload(url: string, blob: Blob): Promise<{ storageId: string }> {
    const runner = await this.runner();
    return this.record("upload", "storage.upload", { url }, async (live) => {
      live.set({ size: blob.size, content_type: blob.type || undefined });
      const result = await runner.upload(url, blob);
      live.set({ storage_id: result.storageId });
      return result;
    });
  }

  /**
   * Convex's `watchQuery`: a stateless watch of a query. The client subscribes the query once
   * however many watches listen, and any watch of the same query reads its latest result while
   * one listens: online the deployment's copy once it landed, offline the store's
   * ({@link Online}). Watching opens the client if it was not opened.
   *
   * @typeParam Query Query reference or public local query declaration.
   * @param query Callable query reference.
   * @param argsAndOptions Query arguments when required by `query`, then Convex's
   * `WatchQueryOptions`, whose `journal` the device has no use for: the core pins a page's end for
   * as long as its query is subscribed.
   * @returns A watch whose listeners are called after each new result. `localQueryResult()` is
   * `undefined` while the query loads and throws the query's error.
   * @throws {@link EmbeddedError} `EMBEDDED_CLOSED` after `close()`.
   */
  watchQuery<Query extends Ref<"query">>(
    query: Query,
    ...argsAndOptions: ArgsAndOptions<Query, WatchQueryOptions>
  ): Watch<FunctionReturnType<Query>>;
  watchQuery(
    query: QueryReference,
    ...argsAndOptions: [Record<string, Value>?, WatchQueryOptions?]
  ): Watch<unknown> {
    this.ensureNotClosed();
    return this.queries.watch(query, argsAndOptions[0] ?? {});
  }

  /**
   * Convex's `ConvexClient.onUpdate`: calls `callback` with the query's result each time one
   * lands, the one already landed included, as {@link EmbeddedClient.watchQuery} reads it, and
   * `onError` (else an unhandled rejection) with the error it throws. A query still loading is not
   * called. Opens the client if it was not opened.
   *
   * @returns Convex's `Unsubscribe`: a function that stops the calls, with `unsubscribe` the same
   * and `getCurrentValue()` the latest result, `undefined` while it loads, throwing the query's
   * error.
   * @throws {@link EmbeddedError} `EMBEDDED_CLOSED` after `close()`.
   */
  onUpdate<Query extends Ref<"query">>(
    query: Query,
    args: FunctionArgs<Query>,
    callback: (result: FunctionReturnType<Query>) => unknown,
    onError?: (error: Error) => unknown,
  ): Unsubscribe<FunctionReturnType<Query>> {
    return new Update(this.watchQuery(query, args), () => this.current(), callback, onError).handle;
  }

  /**
   * Convex's `prewarmQuery`: subscribes the query so a component that reads it next finds its
   * result. The subscription ends on the query's first answer, not after Convex's five seconds:
   * no wait here ends on elapsed time (Principle 3), so `extendSubscriptionFor` is typed `never` and
   * refused where passed anyway.
   */
  prewarmQuery<Query extends Ref<"query">>(
    queryOptions: QueryOptions<Query> & { extendSubscriptionFor?: never },
  ): void {
    if (queryOptions.extendSubscriptionFor !== undefined) {
      throw new EmbeddedUnsupportedError(
        "prewarmQuery's `extendSubscriptionFor` is unsupported: a prewarmed query is held until its first answer.",
      );
    }
    const watch = this.queries.watch(queryOptions.query, queryOptions.args ?? {});
    const stop = watch.onUpdate(() => {
      try {
        if (watch.localQueryResult() === undefined) return;
      } catch {}
      stop();
    });
  }

  /**
   * The paginated watch Convex's `usePaginatedQuery_experimental` reads, which splits and merges
   * pages in Convex's client; the device's pages are the core's ({@link Experimental}), read
   * through `usePaginatedQuery`.
   * @internal
   */
  watchPaginatedQuery(): never {
    throw new EmbeddedUnsupportedError(
      "usePaginatedQuery_experimental is unsupported by Convex Embedded; use usePaginatedQuery.",
    );
  }

  /**
   * Closes the local runtime, replication transport, field handles, and active watchers. Mutations
   * already accepted commit first, and the store is synced as by {@link EmbeddedClient.flush}; a
   * plain Convex mutation or action a socket took and the deployment has not answered rejects
   * `EMBEDDED_HOSTED_INDETERMINATE`; one not yet sent rejects `EMBEDDED_CLOSED`. Every call after
   * it, `flush()` included, throws `EMBEDDED_CLOSED`.
   *
   * @returns Resolves after owned runtime resources have stopped, or rejects with the failure that
   * kept one from stopping cleanly, such as a store's failed shutdown sync. Repeated calls share
   * this result.
   */
  close(): Promise<void> {
    const { life } = this;
    if (life.kind === "fenced") return life.done;
    if (life.kind === "closed") return Promise.resolve();
    const started = this.launched;
    const done = Promise.withResolvers<void>();
    this.life = { kind: "fenced", started, done: done.promise };
    new Promise<void>((resolve) => {
      this.unsaved.close();
      this.apply({
        local: { status: "closed" },
        replication: { status: "closed" },
        session: IDLE_SESSION,
        protocol: "current",
        failure: null,
      });
      for (const watch of this.watches) watch.end();
      resolve(this.drain(started));
    })
      .then(() => {
        this.life = { kind: "closed" };
      })
      .then(done.resolve, done.reject);
    return done.promise;
  }

  /**
   * Makes every write the client committed before the call durable: the store's log is synced,
   * in the browser by the tab that leads the store, so a power cut after it resolves drops none
   * of them. A store with nothing appended since its last sync syncs nothing.
   *
   * @returns Resolves once those writes are synced.
   * @throws {@link EmbeddedError} `EMBEDDED_COMMIT_INDETERMINATE` when the sync fails, which ends
   * the store instance, `EMBEDDED_CLOSED` once the client closed, and `EMBEDDED_STORE_ENDED` once
   * its store has ended.
   */
  async flush(): Promise<void> {
    if (this.ended) throw new EmbeddedClosedError();
    if (!this.opened) return;
    const { runner } = await this.current();
    await runner.flush();
  }

  private drain(started: Promise<ClientState> | undefined): Promise<void> {
    // A runner whose open failed was never adopted, so nothing but this close reaches it.
    const { runner } = this.settings;
    return (
      started !== undefined
        ? // A reset in flight replaces `started`; the store to close is the one it leaves open.
          (this.resetting ?? Promise.resolve())
            .then(() => this.started)
            .then(
              async ({ close }) => {
                runner?.forgo?.();
                await Promise.allSettled(this.inflight);
                await close();
              },
              () => runner?.close?.(),
            )
        : Promise.resolve().then(() => runner?.close?.())
    ).then(() => undefined);
  }

  async [Symbol.asyncDispose](): Promise<void> {
    await this.close();
  }

  /**
   * Subscribes `watch` on the runner; the unsubscriber is what it returns. @internal
   * See {@link Waits}.
   */
  subscribe(
    watch: QueryWatch,
    query: QueryReference,
    args: Record<string, unknown>,
    publish: (value: unknown, error: unknown, transition: Transition | undefined) => void,
  ): Promise<StopOnUpdate> {
    this.ensureNotClosed();
    if (!this.opened) this.start().catch(() => undefined);
    this.watches.add(watch);
    return this.current().then(
      async ({ runner }) => {
        await this.installing;
        const target = reference(query, runner.local.configured);
        const stop = runner.watch(
          target,
          args,
          (value, info) => publish(value, undefined, info?.transition),
          (error, info) => publish(undefined, error, info?.transition),
        );
        return () => {
          this.watches.delete(watch);
          stop();
        };
      },
      (error: unknown) => {
        // A store an ended worker held reopens on the application's next call or the page's next
        // wake, which resubscribes this watch; until then it reads as loading
        //.
        if (StoreHeldError.decode(error) !== undefined) return () => this.watches.delete(watch);
        this.watches.delete(watch);
        throw error;
      },
    );
  }

  /**
   * Drops the signed-in user's stored rows, as {@link Clear} states: every table, field copy and id
   * the user's partition holds, and a new replica for it. Writes not yet sent stay in the outbox
   * and sync, so nothing is lost; other users' partitions are untouched. Call it once
   * `connectionState().inflightMutations` is 0 to leave nothing of the user on the device. Unlike
   * {@link EmbeddedClient.reset}, which erases the whole store and its outbox, it loses no write.
   * Watches reread the emptied partition.
   *
   * @returns Resolves once the partition is empty.
   * @throws {@link EmbeddedError} `EMBEDDED_CLOSED` after `close()`.
   */
  async clear(): Promise<void> {
    const runner = await this.runner();
    await runner.rows.clear();
  }

  /**
   * Deletes this client's whole local store, its outbox of unsent writes with it, then the key it
   * was sealed under and, where its host keeps it beside the store, this device's key for it, and
   * opens it again empty under fresh keys with the same options: every
   * write not yet synced, every local table, every revision only this device holds, and every file
   * not yet uploaded is gone. Meant for a store whose outbox the client cannot read
   * (`EMBEDDED_STORE_INCOMPATIBLE`), or whose key or device key no read takes whole
   * (`EMBEDDED_STORAGE` at every open); a store of another layout or key needs none, since open empties it and replays its
   * outbox. It works whenever it is called; calls made while it runs wait for the fresh store.
   *
   * @returns Resolves once the empty store is open. Concurrent calls share one reset.
   * @throws {@link EmbeddedClosedError} after `close`.
   */
  reset(): Promise<void> {
    if (this.restart.kind === "reset") return this.restart.done;
    const { runner } = this.settings;
    const erasing =
      runner?.reset !== undefined &&
      !this.ended &&
      this.restart.kind === "idle" &&
      this.state.get().local.status === "ready"
        ? runner.reset()
        : this.erase();
    const done: Promise<void> = erasing.finally(() => {
      if (this.restart.kind === "reset" && this.restart.done === done)
        this.restart = { kind: "idle" };
    });
    this.restart = { kind: "reset", done };
    return done;
  }

  private async erase(): Promise<void> {
    if (this.ended) throw new EmbeddedClosedError();
    await this.resetting;
    const watches = Array.from(this.watches);
    const { runner } = this.settings;
    const wasOpen = this.opened;
    if (runner?.reset !== undefined && wasOpen) {
      // A live runner resets with every tab of its scope and reopens the store itself; the calls
      // and watches it holds wait for the fresh store there.
      const live = await this.started.then(
        () => true,
        () => false,
      );
      if (live) {
        await runner.reset();
        return;
      }
    }
    if (wasOpen) {
      const state = await this.started.catch(() => undefined);
      runner?.forgo?.();
      await Promise.allSettled(this.inflight);
      await Promise.all(watches.map((watch) => watch.detach()));
      await state?.release();
    }
    await this.delete();
    if (this.ended) throw new EmbeddedClosedError();
    if (!wasOpen) return this.start();
    await this.relaunch(watches);
  }

  /**
   * Opens the client again once its runner says the failure that ended its store may have passed,
   * whether its open failed or a later generation did, or once the application calls it while its
   * runner's store is held: every watch resubscribes on the store it opens. A reset in flight waits
   * for it, and a wake while it runs joins it.
   */
  private revive(): void {
    if (this.ended || !this.opened || this.restart.kind !== "idle") return;
    const watches = Array.from(this.watches);
    const done: Promise<void> = (async () => {
      const state = await this.started.catch(() => undefined);
      await Promise.all(watches.map((watch) => watch.detach()));
      await state?.release();
      await this.relaunch(watches);
    })()
      .catch(() => undefined)
      .then(() => {
        if (this.restart.kind === "revive" && this.restart.done === done)
          this.restart = { kind: "idle" };
      });
    this.restart = { kind: "revive", done };
  }

  private async relaunch(watches: readonly QueryWatch[]): Promise<void> {
    this.apply({
      local: { status: "unopened" },
      replication: this.hosted === undefined ? { status: "disabled" } : { status: "unopened" },
    });
    const started = this.launch();
    const { life } = this;
    if (life.kind === "fenced") this.life = { ...life, started };
    else if (life.kind !== "closed") this.life = { kind: "open", started };
    try {
      await started;
    } catch (error) {
      this.failLocalStart(error);
      throw error;
    }
    this.apply(this.readyFrame);
    for (const watch of watches) watch.attach();
  }

  /** The client's state once any reset in flight has finished. */
  private async current(): Promise<ClientState> {
    if (this.settings.runner?.held === true) this.revive();
    await this.resetting;
    return await this.started;
  }

  /**
   * A call's arguments as this client hands them on: checked, every absent field left out. A page
   * posts them to its worker, whose structured clone is the copy the handler runs on, so they are
   * shared as they are.
   */
  protected args(args: Record<string, Value> | undefined): Record<string, Value | undefined> {
    return RuntimeValue.object(args ?? {}, 1, "share");
  }

  protected async launch(): Promise<ClientState> {
    const { runner } = this.settings;
    if (runner === undefined)
      throw new EmbeddedInvalidArgumentError("The embedded client has no runner or store.");
    return this.adopt(runner);
  }

  /** Deletes the local store, which no runtime of this client holds. */
  protected async delete(): Promise<void> {
    const { runner } = this.settings;
    if (runner?.reset === undefined)
      throw new EmbeddedUnsupportedError("This embedded runtime cannot reset its local store.");
    await runner.reset();
  }

  private async adopt(runner: EmbeddedRunner): Promise<ClientState> {
    const forwarding: NonNullable<typeof this.forwarding> = { runner, stop: undefined };
    this.forwarding = forwarding;
    this.forward(this.tracer.observed);
    const stops = [runner.connection?.subscribe((frame) => this.apply(frame))];
    const stop = (): void => {
      forwarding.stop?.();
      forwarding.stop = undefined;
      if (this.forwarding === forwarding) this.forwarding = undefined;
      for (const stop of stops) stop?.();
    };
    try {
      if (this.ended) throw new EmbeddedClosedError();
      // Subscribed before the open: the runtime reports a state once, as it moves, so a frame it
      // reports while it opens would otherwise never reach this client.
      await runner.open?.();
      return {
        close: async () => {
          stop();
          await runner.close?.();
        },
        release: async () => stop(),
        runner,
      };
    } catch (error) {
      stop();
      throw error;
    }
  }

  /**
   * Argument and result images are only rendered when someone observes the trace, and never show
   * a code or a sealed value ({@link Recorded}): a mutation's image waits for the runner to name
   * its sealed arguments, and an action's for the fields its schema seals, every argument of an
   * action redacted while any is sealed, for an action hands its arguments to mutations whole;
   * neither is set if it cannot be; an answer's size waits for the fields its schema seals, and is
   * never set beside a document holding one.
   */
  private async record<T>(
    kind: "query" | "mutation" | "action" | "upload",
    name: string,
    args: Record<string, Value | undefined>,
    run: (live: Live) => Promise<T>,
    runner?: Runner,
  ): Promise<T> {
    const observed = this.tracer.observed;
    const keys = name.startsWith(`${KEYS}:`);
    const named =
      !observed || keys || runner === undefined
        ? undefined
        : kind === "mutation"
          ? runner.sealed(name)
          : kind === "action"
            ? this.sealed(runner).then((fields) => (fields.size === 0 ? [] : Object.keys(args)))
            : undefined;
    const image =
      !observed || named !== undefined ? undefined : redacted(args, keys ? Object.keys(args) : []);
    return this.tracer.span(
      `client.${kind}`,
      { function: name, ...(image === undefined ? {} : { args: image }) },
      async (live) => {
        void named?.then(
          (sealed) => live.set({ args: redacted(args, sealed) }),
          () => undefined,
        );
        const result = await run(live);
        if (observed && !keys) {
          const fields =
            runner === undefined
              ? new Set<string>()
              : await this.sealed(runner).catch(() => undefined);
          if (fields !== undefined && !holdsSealed(result, fields))
            live.set({ result_size: debugText(result).length });
        }
        return result;
      },
    );
  }

  private sealed(runner: Runner): Promise<ReadonlySet<string>> {
    if (this.seals?.runner !== runner)
      this.seals = {
        runner,
        fields: runner.schema
          .read()
          .then(
            (tables) =>
              new Set(
                tables.flatMap((table) => (table.sealedFields ?? []).map(({ field }) => field)),
              ),
          ),
      };
    return this.seals.fields;
  }

  private forward(observed: boolean): void {
    const forwarding = this.forwarding;
    if (forwarding === undefined || forwarding.runner.trace === this.tracer) return;
    if (!observed) {
      forwarding.stop?.();
      forwarding.stop = undefined;
      return;
    }
    forwarding.stop ??= forwarding.runner.trace.subscribe((span) => this.tracer.publish(span));
  }

  /**
   * Applies one ordered connection frame; a closed client accepts only its closing frame. A write
   * the deployment refused is logged as Convex's client logs a failed mutation (convex-js
   * `RequestManager.onResponse`, `logForFunction`): its call resolved at its local commit
   * ({@link Logged}), so the log is where its caller learns of it.
   */
  protected apply(frame: ConnectionFrame): void {
    for (const { functionName, code, message, mutationId } of frame.refused ?? [])
      this.log.error(`[CONVEX M(${functionName})] ${code}: ${message} (mutation ${mutationId})`);
    for (const { logged } of frame.logs ?? []) this.lines.print(logged);
    if (frame.shared !== undefined) this.shared.write(frame.shared);
    if (frame.peers !== undefined) {
      this.reported.write(frame.peers);
      this.rooms.write(peerRooms(frame.peers));
    }
    if (frame.keys !== undefined) this.keys.write(frame.keys);
    if (frame.invite !== undefined) this.invites.frame(frame.invite);
    const current = this.state.get();
    const local = frame.local ?? current.local;
    const replication = frame.replication ?? current.replication;
    const session = frame.session ?? current.session;
    const protocol = frame.protocol ?? current.protocol;
    const failure = frame.failure === undefined ? current.failure : frame.failure;
    if (this.ended && (local.status !== "closed" || replication.status !== "closed")) return;
    const next = Object.freeze({
      local: Object.freeze(local),
      replication: Object.freeze(replication),
      session: Object.freeze(session),
      protocol,
      failure,
    });
    if (!RuntimeValue.equal(current, next)) this.state.write(next);
  }

  private get readyFrame(): ConnectionFrame {
    return { local: { status: "ready" } };
  }

  private failLocalStart(cause: unknown): void {
    const error = connectionError(cause, "EMBEDDED_RUNTIME");
    this.apply({ local: { error, status: "failed" } });
    this.blockReplication(
      connectionError(cause, "EMBEDDED_RUNTIME", "Embedded runtime failed to start"),
    );
  }

  private blockReplication(error: EmbeddedConnectionError): void {
    if (this.state.get().replication.status !== "unopened") return;
    this.apply({ replication: { error, status: "blocked" } });
  }

  /** The runner once the client is open; a call made before `open` opens it, as Convex's client connects on first use. */
  private async runner(): Promise<Runner> {
    this.ensureNotClosed();
    if (!this.opened) this.start().catch(() => undefined);
    const { runner } = await this.current();
    await this.installing;
    return runner;
  }

  /** {@link Stranded} */
  private writer(): Runner | undefined {
    this.ensureNotClosed();
    const { runner } = this.settings;
    if (runner === undefined) return undefined;
    if (!this.opened) this.start().catch(() => undefined);
    else if (runner.held === true) this.revive();
    return runner;
  }

  private ensureNotClosed(): void {
    if (this.ended) throw new EmbeddedClosedError();
  }

  /** Writes Convex's view of the connection where one of its facts moved. */
  private converge(): void {
    const { session, protocol, failure } = this.state.get();
    const next = convexState(session);
    if (JSON.stringify(next) !== JSON.stringify(this.convex.get())) this.convex.write(next);
    if (protocol !== this.protocolState.get()) this.protocolState.write(protocol);
    if (!RuntimeValue.equal(failure, this.failureState.get())) this.failureState.write(failure);
  }

  /**
   * Sets the source the client's token provider reads (Convex's `setAuth`), or none
   * (`clearAuth`). The core reads its token, admits the identity it names and reports `onChange`
   * once; every call and watch made after waits for that. What the client ran as is withdrawn the
   * moment this is called.
   */
  private install(
    fetchToken: AuthTokenFetcher | undefined,
    change: ((authenticated: boolean) => void) | undefined,
  ): void {
    const source: AuthSource | undefined =
      fetchToken === undefined
        ? undefined
        : {
            token: async (forceRefreshToken) => {
              const token = (await fetchToken({ forceRefreshToken })) ?? null;
              if (this.installed?.source === source) this.held = token ?? undefined;
              return token;
            },
            change: (authenticated) => {
              if (!authenticated && this.installed?.source === source) this.held = undefined;
              if (this.reporting !== source) return;
              try {
                change?.(authenticated);
              } catch (error) {
                reportListenerError(error);
              }
            },
          };
    this.installed = { source };
    this.reporting = undefined;
    this.held = undefined;
    const { runner } = this.settings;
    if (runner !== undefined) {
      this.installing = this.hand(runner, source);
      return;
    }
    if (!this.opened) return;
    const installed = this.installing
      .catch(() => undefined)
      .then(async () => {
        const { runner } = await this.current();
        await this.hand(runner, source);
      });
    this.installing = installed;
  }

  /**
   * Hands the runtime it launched the source the application set before it launched: a new store
   * has been told none.
   */
  protected async reinstall(runner: Runner): Promise<void> {
    if (this.installed === undefined) return;
    await this.hand(runner, this.installed.source);
  }

  private async hand(runner: Runner, source: AuthSource | undefined): Promise<void> {
    await runner.identity.set(source);
    if (this.installed?.source === source) this.reporting = source;
  }
}

/** {@link Client} */
type Life =
  | { kind: "unopened" }
  | { kind: "open"; started: Promise<ClientState> }
  | { kind: "fenced"; started: Promise<ClientState> | undefined; done: Promise<void> }
  | { kind: "closed" };

type Restart =
  | { kind: "idle" }
  | { kind: "reset"; done: Promise<void> }
  | { kind: "revive"; done: Promise<void> };

/** Convex's `ConnectionState` of the replication session, which carries every call of the client's. */
function convexState(session: SessionState): ConnectionState {
  const oldest = session.timeOfOldestInflightRequest;
  return {
    hasInflightRequests: session.hasInflightRequests,
    isWebSocketConnected: session.isWebSocketConnected,
    timeOfOldestInflightRequest: oldest === null ? null : new Date(oldest),
    hasEverConnected: session.hasEverConnected,
    connectionCount: session.connectionCount,
    connectionRetries: session.connectionRetries,
    inflightMutations: session.inflightMutations,
    inflightActions: session.inflightActions,
  };
}

function reference(ref: Ref<FunctionKind>, localConfigured: boolean): RuntimeReference {
  const local = Registration.decode(ref);
  if (local === undefined) return ref;
  const name = local[EMBEDDED_LOCAL_REFERENCE];
  if (name === undefined) {
    throw new EmbeddedInvalidArgumentError(
      localConfigured
        ? "This device-only function is not registered under the configured local directories, or the embedded client has not finished starting."
        : LOCAL_UNCONFIGURED_ERROR,
    );
  }
  return name;
}

/** `args`' image, each argument `sealed` names shown as `sealed` alone ({@link Recorded}). */
function redacted(args: Record<string, Value | undefined>, sealed: readonly string[]): string {
  const image: Record<string, Value | undefined> = { ...args };
  for (const name of sealed) if (Object.hasOwn(image, name)) image[name] = "sealed";
  return debugText(image);
}

/**
 * Whether `value` carries a document, an object whose `_id` is a string, holding a field of
 * `fields`: its size would give that value's plaintext length ({@link Recorded}).
 */
function holdsSealed(value: unknown, fields: ReadonlySet<string>): boolean {
  if (fields.size === 0 || typeof value !== "object" || value === null) return false;
  if (value instanceof ArrayBuffer || ArrayBuffer.isView(value)) return false;
  if (Array.isArray(value)) return value.some((each) => holdsSealed(each, fields));
  const document = "_id" in value && typeof value._id === "string";
  return Object.entries(value).some(
    ([key, each]) => (document && fields.has(key)) || holdsSealed(each, fields),
  );
}

function debugText(value: unknown): string {
  try {
    return JSON.stringify(RuntimeValue.convexJson(RuntimeValue.check(value)));
  } catch {
    return JSON.stringify(String(value));
  }
}
