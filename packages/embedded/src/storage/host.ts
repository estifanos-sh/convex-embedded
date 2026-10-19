import { EmbeddedOfflineError } from "../lib/error";
import type {
  CoreAnswer,
  FetchReply,
  FetchRequest,
  ReadReport,
  Tick,
  Upload,
  UploadReply,
} from "./call";
import { decodeTick } from "./shape";
import type { AuthSource, RemoteStartOptions, RemoteTransportHost, WatchHandler } from "./types";

/**
 * What a store calls back on its host: the token providers the application installed, and the
 * notify and transport of the remote client it was started with. Before a start, and after its
 * client stops, a transport call answers as having nothing.
 */
export class Host {
  private options: RemoteStartOptions | undefined;
  #token: string | null = null;
  private readonly watched = new Map<number, WatchHandler>();
  private readonly moves = new Set<(tables: ReadonlySet<string>) => void>();
  private readonly enters = new Set<(key: string) => void>();
  /** The providers not replaced: a cleared one has no source, and its token is none. */
  private readonly sources = new Map<number, AuthSource | undefined>();
  /** The providers just replaced, which the core may still report signed out. */
  private readonly retired = new Map<number, AuthSource>();
  private watches = 0;

  start(options: RemoteStartOptions): void {
    this.options = options;
    this.#token = null;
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

  evaluated(watch: number, run: number, answer: CoreAnswer, reads: ReadReport): void {
    this.watched.get(watch)?.evaluated(run, answer, reads);
  }

  publish(watch: number, run: number, at: number): void {
    this.watched.get(watch)?.publish(run, at);
  }

  moved(listener: (tables: ReadonlySet<string>) => void): () => void {
    this.moves.add(listener);
    return () => this.moves.delete(listener);
  }

  entered(listener: (key: string) => void): () => void {
    this.enters.add(listener);
    return () => this.enters.delete(listener);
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

  /** A tick's changed tables reach the listeners before the runs the tick owes begin. */
  tap(tick: Tick): void {
    if (this.moves.size === 0) return;
    const tables = new Set<string>();
    for (const event of tick.events) {
      if (event.kind === "row") tables.add(event.row.table);
      else if (event.kind === "revision") tables.add(event.reroot.table);
    }
    if (tables.size === 0) return;
    for (const move of this.moves) move(tables);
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

  async notify(tick: Tick): Promise<void> {
    this.options?.notify?.(decodeTick(tick));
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

  async backoff(): Promise<void> {
    this.transport().backoff();
  }

  async synced(): Promise<void> {
    this.transport().synced();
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

  private transport(): RemoteTransportHost {
    const transport = this.options?.transport;
    if (transport === undefined)
      throw new EmbeddedOfflineError("the remote client was started without a transport");
    return transport;
  }
}
