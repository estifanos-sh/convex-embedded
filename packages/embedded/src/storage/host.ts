import type { Invite } from "./invite";
import { EmbeddedOfflineError } from "../lib/error";
import { Signal } from "../lib/signal";
import type {
  FetchReply,
  FetchRequest,
  KeysReport,
  Logged,
  Span,
  Status,
  Upload,
  UploadReply,
} from "./call";
import type {
  AuthSource,
  RemoteStartOptions,
  RemoteTick,
  Released,
  RemoteTransportHost,
  WatchHandler,
} from "./types";
import type { Slot } from "./slot";
import type { Invited, Labeled } from "../../../../docs/spec/sync/keys.yaml";
import type { NativeEndpoints, Peers, Shared } from "./peer";
import type { Observed } from "../../../../docs/spec/sync/peers.yaml";
import type { Urls } from "../../../../docs/spec/queries/watches.yaml";

/**
 * What a store calls back on its host: the token source each client's provider was set to, the
 * transport of the remote client it was started with, and what replication reports. Before a
 * start, and after its client stops, a transport call answers as having nothing.
 */
export class Host {
  private options: RemoteStartOptions | undefined;
  private readonly watched = new Map<number, WatchHandler>();
  private readonly enters = new Set<(key: string) => void>();
  private readonly holders = new Set<(provider: number | undefined) => void>();
  private readonly leases = new Set<
    (held: readonly string[], released: readonly string[]) => void
  >();
  private readonly attends = new Set<(client: string) => void>();
  private readonly unattended: string[] = [];
  private readonly deposals = new Set<(error: Error) => void>();
  private readonly faults = new Set<(span: string, error: string) => void>();
  private readonly spans = new Set<(span: Span) => void>();
  private readonly logs = new Set<(provider: number | undefined, logged: Logged) => void>();
  private readonly reports = new Set<(status: Status) => void>();
  private readonly turns = new Set<(tick: RemoteTick) => void>();
  private readonly migrations = new Set<(phase: string, records: number) => void>();
  /** The source each client's provider was last set to; a cleared one has none. */
  private readonly sources = new Map<number, AuthSource | undefined>();
  private watches = 0;
  /** What ended the core under its host, once a turn threw or the module under it trapped. */
  private failure: Error | undefined;
  private readonly ends = new Set<(error: Error) => void>();
  /**
   * The device's Ed25519 public key for the partition the store stands in, as the core last named
   * it: none before its secret slot answered, and none while the store stands in a partition whose
   * key it does not hold yet.
   */
  readonly device = new Signal<Uint8Array | undefined>(undefined);
  /** Where the store's session stands, as the core's `shared` effect last named it. */
  readonly shared = new Signal<Shared>({ open: false, links: 0 });
  /** The observed reports, as the core's `peers` and `keys` effects last sent them ({@link Observed}). */
  readonly peers = new Signal<Peers | undefined>(undefined);
  readonly keys = new Signal<KeysReport | undefined>(undefined);
  /**
   * The share the invite this device minted last owes, as the core's `share` effect named it
   * ({@link Invited}).
   */
  readonly invites = new Signal<Invite | undefined>(undefined);

  /**
   * `slot` is where this host keeps the device's key, one slot a principal; none where the
   * platform under it performs the slot itself (React Native's module). `endpoints` opens the
   * endpoint a session links through; none where the artifact has no endpoint.
   */
  /**
   * `label` is the host's name of this device, its model or its browser or runtime and platform
   * and never a host name, which its account seals ({@link Labeled}).
   */
  constructor(
    readonly label: string,
    readonly slot?: Slot,
    readonly endpoints?: NativeEndpoints,
  ) {}

  start(options: RemoteStartOptions): void {
    this.options = options;
  }

  stop(): void {
    this.options = undefined;
  }

  /** Files a watch's handler under the id the core knows it by; one of an ended core is answered. */
  watching(handler: WatchHandler): number {
    this.watches += 1;
    if (this.failure === undefined) this.watched.set(this.watches, handler);
    else handler.end(this.failure);
    return this.watches;
  }

  unwatch(watch: number): void {
    this.watched.delete(watch);
  }

  /** Hands `released` to each of `subscribers`: one promise for those delivered asynchronously. */
  publish(
    subscribers: readonly number[],
    { answer, edits, puts, transition, owed }: Omit<Released, "recipients" | "patched">,
  ): Promise<void> | undefined {
    // Taken before any is handed it: a callback that closes another subscriber must not make
    // the batch smaller than the count its publication holds.
    const handlers = subscribers.flatMap((subscriber) => this.watched.get(subscriber) ?? []);
    const released: Released = {
      answer,
      edits,
      puts,
      transition,
      owed,
      recipients: handlers.length,
      patched: handlers.every((handler) => handler.patched),
    };
    let delivering: Array<Promise<void>> | undefined;
    for (const handler of handlers) {
      const delivery = handler.publish(released);
      if (delivery !== undefined) (delivering ??= []).push(delivery);
    }
    return delivering === undefined ? undefined : Promise.all(delivering).then(() => undefined);
  }

  /** {@link Urls} */
  leased(listener: (held: readonly string[], released: readonly string[]) => void): () => void {
    this.leases.add(listener);
    return () => this.leases.delete(listener);
  }

  lease(held: readonly string[], released: readonly string[]): void {
    for (const listener of this.leases) listener(held, released);
  }

  /** Told once the core ends under its host; a core already ended tells it at once. */
  ended(listener: (error: Error) => void): () => void {
    if (this.failure !== undefined) {
      listener(this.failure);
      return () => undefined;
    }
    this.ends.add(listener);
    return () => this.ends.delete(listener);
  }

  /**
   * The core ended under its host: its listeners are told, then every open watch is answered
   * `error`. A worker's supervisor, told first, fails its pages, which answer their own watches,
   * so the worker's answers that follow reach no page watch twice.
   */
  end(error: Error): void {
    if (this.failure !== undefined) return;
    this.failure = error;
    const ends = [...this.ends];
    this.ends.clear();
    for (const listener of ends) listener(error);
    const watched = [...this.watched.values()];
    this.watched.clear();
    for (const handler of watched) handler.end(error);
  }

  entered(listener: (key: string) => void): () => void {
    this.enters.add(listener);
    return () => this.enters.delete(listener);
  }

  held(listener: (provider: number | undefined) => void): () => void {
    this.holders.add(listener);
    return () => this.holders.delete(listener);
  }

  attended(listener: (client: string) => void): () => void {
    this.attends.add(listener);
    for (const client of this.unattended.splice(0)) listener(client);
    return () => this.attends.delete(listener);
  }

  attend(client: string): void {
    if (this.attends.size === 0) this.unattended.push(client);
    for (const listener of this.attends) listener(client);
  }

  deposed(listener: (error: Error) => void): () => void {
    this.deposals.add(listener);
    return () => this.deposals.delete(listener);
  }

  /** A newer term, or a second leader of this one, superseded the term. */
  depose(error: Error): void {
    for (const listener of this.deposals) listener(error);
  }

  faulted(listener: (span: string, error: string) => void): () => void {
    this.faults.add(listener);
    return () => this.faults.delete(listener);
  }

  /** The core's own work failed in `span`. */
  fault(span: string, error: string): void {
    for (const listener of this.faults) listener(span, error);
  }

  spanned(listener: (span: Span) => void): () => void {
    this.spans.add(listener);
    return () => this.spans.delete(listener);
  }

  /** docs/spec/sync/status.yaml, Emitted */
  span(span: Span): void {
    for (const listener of this.spans) listener(span);
  }

  logged(listener: (provider: number | undefined, logged: Logged) => void): () => void {
    this.logs.add(listener);
    return () => this.logs.delete(listener);
  }

  /** The console output of a deployment answer, for the client of `provider` that made the call. */
  log(provider: number | undefined, logged: Logged): void {
    for (const listener of this.logs) listener(provider, logged);
  }

  reported(listener: (status: Status) => void): () => void {
    this.reports.add(listener);
    return () => this.reports.delete(listener);
  }

  turned(listener: (tick: RemoteTick) => void): () => void {
    this.turns.add(listener);
    return () => this.turns.delete(listener);
  }

  migrated(listener: (phase: string, records: number) => void): () => void {
    this.migrations.add(listener);
    return () => this.migrations.delete(listener);
  }

  /** Where replication stands now. */
  report(status: Status): void {
    for (const listener of this.reports) listener(status);
  }

  /** What a replication turn did. */
  turn(tick: RemoteTick): void {
    for (const listener of this.turns) listener(tick);
  }

  /** A unit of the store's migration to the installed schema ran. */
  migrate(phase: string, records: number): void {
    for (const listener of this.migrations) listener(phase, records);
  }

  /** The store moved to the identity partition `key`. */
  enter(key: string): void {
    for (const enter of this.enters) enter(key);
  }

  /** The replication session takes its tokens from `provider` now, or from none. */
  hold(provider: number | undefined): void {
    for (const listener of this.holders) listener(provider);
  }

  /** Sets the source the token reads of `provider` are answered from. */
  provide(provider: number, source: AuthSource | undefined): void {
    this.sources.set(provider, source);
  }

  /** Drops the provider of a client that left. */
  retire(provider: number): void {
    this.sources.delete(provider);
  }

  /** The provider's `onChange`. */
  change(provider: number, authenticated: boolean): void {
    this.sources.get(provider)?.change(authenticated);
  }

  /**
   * A token of the source `provider` is set to now: none for one cleared. A read the core asked
   * of a source since replaced is answered from the new one, which the core lets go of unread.
   */
  async auth(forceRefreshToken: boolean, provider: number): Promise<string | null> {
    return (await this.sources.get(provider)?.token(forceRefreshToken)) ?? null;
  }

  connect(socket: number, url: string, convexClientHeader: string): Promise<void> {
    return this.transport().connect({ socket, url, convexClientHeader });
  }

  send(socket: number, message: string): Promise<void> {
    return this.transport().send({ socket, message });
  }

  async close(socket: number): Promise<void> {
    return this.transport().close({ socket });
  }

  /**
   * An action's `fetch`, performed by the host's own: redirects are not followed, since the
   * action's `fetch` follows them itself, as Convex's runtime does.
   */
  async fetch(request: FetchRequest): Promise<FetchReply> {
    const response = await globalThis.fetch(request.url, {
      method: request.method,
      headers: request.headers.map(({ name, value }) => [name, value]),
      ...(request.body === undefined ? {} : { body: request.body.slice() }),
      redirect: "manual",
    });
    const headers: Array<{ name: string; value: string }> = [];
    response.headers.forEach((value, name) => headers.push({ name, value }));
    return {
      status: response.status,
      statusText: response.statusText,
      headers,
      // oxlint-disable-next-line eslint/no-restricted-properties -- a Response, unlike React Native's Blob, answers `arrayBuffer`; an Expo action's fetch is not measured on a device.
      body: new Uint8Array(await response.arrayBuffer()),
      url: response.url,
    };
  }

  upload(op: number, upload: Upload): Promise<UploadReply> {
    return this.transport().upload({ op, ...upload });
  }

  download(op: number, url: string, chunk: number): Promise<number> {
    return this.transport().download({ op, url, chunk });
  }

  cancel(op: number): void {
    this.transport().cancel({ op });
  }

  private transport(): RemoteTransportHost {
    const transport = this.options?.transport;
    if (transport === undefined)
      throw new EmbeddedOfflineError("the remote client was started without a transport");
    return transport;
  }
}
