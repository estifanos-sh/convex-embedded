import { EmbeddedOfflineError } from "../lib/error";
import type { FetchReply, FetchRequest, Status, Upload, UploadReply } from "./call";
import type {
  AuthSource,
  RemoteStartOptions,
  RemoteTick,
  Released,
  RemoteTransportHost,
  WatchHandler,
} from "./types";

/**
 * What a store calls back on its host: the token providers the application installed, the
 * transport of the remote client it was started with, and what replication reports. Before a
 * start, and after its client stops, a transport call answers as having nothing.
 */
export class Host {
  private options: RemoteStartOptions | undefined;
  #token: string | null = null;
  private readonly watched = new Map<number, WatchHandler>();
  private readonly enters = new Set<(key: string) => void>();
  private readonly faults = new Set<(span: string, error: string) => void>();
  private readonly reports = new Set<(status: Status) => void>();
  private readonly turns = new Set<(tick: RemoteTick) => void>();
  private readonly migrations = new Set<(phase: string, records: number) => void>();
  /** The providers not replaced: a cleared one has no source, and its token is none. */
  private readonly sources = new Map<number, AuthSource | undefined>();
  /** The providers just replaced, which the core may still report signed out. */
  private readonly retired = new Map<number, AuthSource>();
  private watches = 0;

  start(options: RemoteStartOptions): void {
    if (this.options?.provider !== options.provider) this.#token = null;
    this.options = options;
  }

  stop(): void {
    this.options = undefined;
    this.#token = null;
  }

  /** Files a watch's handler under the id the core knows it by. */
  watching(handler: WatchHandler): number {
    this.watches += 1;
    this.watched.set(this.watches, handler);
    return this.watches;
  }

  unwatch(watch: number): void {
    this.watched.delete(watch);
  }

  /** Hands `released` to each of `subscribers`: one promise for those delivered asynchronously. */
  publish(
    subscribers: readonly number[],
    { answer, edits }: Omit<Released, "recipients">,
  ): Promise<void> | undefined {
    // Taken before any is handed it: a callback that closes another subscriber must not make
    // the batch smaller than the count its publication holds.
    const handlers = subscribers.flatMap((subscriber) => this.watched.get(subscriber) ?? []);
    const released: Released = { answer, edits, recipients: handlers.length };
    let delivering: Array<Promise<void>> | undefined;
    for (const handler of handlers) {
      const delivery = handler.publish(released);
      if (delivery !== undefined) (delivering ??= []).push(delivery);
    }
    return delivering === undefined ? undefined : Promise.all(delivering).then(() => undefined);
  }

  entered(listener: (key: string) => void): () => void {
    this.enters.add(listener);
    return () => this.enters.delete(listener);
  }

  faulted(listener: (span: string, error: string) => void): () => void {
    this.faults.add(listener);
    return () => this.faults.delete(listener);
  }

  /** The core's own work failed in `span`. */
  fault(span: string, error: string): void {
    for (const listener of this.faults) listener(span, error);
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

  /** Files the token provider `provider`, which replaces `replaces`. */
  provide(provider: number, source: AuthSource | undefined, replaces: number | undefined): void {
    this.retired.clear();
    if (replaces !== undefined) {
      const old = this.sources.get(replaces);
      this.sources.delete(replaces);
      if (old !== undefined) this.retired.set(replaces, old);
    }
    this.sources.set(provider, source);
  }

  /** Drops the provider whose page is gone. */
  retire(provider: number): void {
    this.sources.delete(provider);
    this.retired.delete(provider);
  }

  /** The provider's `onChange`. */
  change(provider: number, authenticated: boolean): void {
    (this.sources.get(provider) ?? this.retired.get(provider))?.change(authenticated);
  }

  /** The token the provider last handed the running client, `null` before one or after it stops. */
  get token(): string | null {
    return this.#token;
  }

  /**
   * The provider's token: none for a provider that was cleared. A provider the application has
   * since replaced answers no token, so a session bound to it never authenticates as another.
   */
  async auth(forceRefreshToken: boolean, provider: number): Promise<string | null> {
    const options = this.options;
    if (!this.sources.has(provider))
      throw new EmbeddedOfflineError("the token provider was replaced");
    const token = (await this.sources.get(provider)?.token(forceRefreshToken)) ?? null;
    if (options !== undefined && this.options === options && options.provider === provider)
      this.#token = token;
    return token;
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
