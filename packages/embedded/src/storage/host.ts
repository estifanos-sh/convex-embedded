import type { Invite } from "./invite";
import { EmbeddedOfflineError } from "../lib/error";
import { Signal } from "../lib/signal";
import type {
  Failure,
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
import type { Observed } from "../../../../docs/spec/sync/peers.yaml";
import type { Urls } from "../../../../docs/spec/queries/watches.yaml";
import type {
  Ended,
  Linked,
  Performed,
  Slotted,
  Sourced,
} from "../../../../docs/spec/runtime/port.yaml";
import type {
  Deposed,
  Keys,
  Migrated,
  Moved,
  Phase,
  Providers,
  Ticks,
  Trace,
  Watch,
} from "../../../../docs/spec/runtime/calls.yaml";
import type { NativeEndpoints, Peers } from "./peer";

/** {@link Sourced} */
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
  private readonly faults = new Set<(span: string, failure: Failure) => void>();
  private readonly spans = new Set<(span: Span) => void>();
  private readonly logs = new Set<(provider: number | undefined, logged: Logged) => void>();
  private readonly reports = new Set<(status: Status) => void>();
  private readonly turns = new Set<(tick: RemoteTick) => void>();
  private readonly migrations = new Set<(phase: string, records: number) => void>();
  /** {@link Sourced} */
  private readonly sources = new Map<number, AuthSource | undefined>();
  private watches = 0;
  /** {@link Ended} */
  private failure: Error | undefined;
  private readonly ends = new Set<(error: Error) => void>();
  /** {@link Slotted} {@link Keys} */
  readonly device = new Signal<Uint8Array | undefined>(undefined);
  /** {@link Observed} */
  readonly peers = new Signal<Peers | undefined>(undefined);
  readonly keys = new Signal<KeysReport | undefined>(undefined);
  /** {@link Invited} */
  readonly invites = new Signal<Invite | undefined>(undefined);

  /** {@link Slotted} {@link Linked} */
  /** {@link Labeled} */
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

  /** {@link Watch} */
  watching(handler: WatchHandler): number {
    this.watches += 1;
    if (this.failure === undefined) this.watched.set(this.watches, handler);
    else handler.end(this.failure);
    return this.watches;
  }

  unwatch(watch: number): void {
    this.watched.delete(watch);
  }

  /** {@link Performed} */
  publish(
    subscribers: readonly number[],
    { answer, edits, puts, transition, owed }: Omit<Released, "recipients" | "patched">,
  ): Promise<void> | undefined {
    // docs/spec/runtime/port.yaml, Performed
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

  /** {@link Ended} */
  ended(listener: (error: Error) => void): () => void {
    if (this.failure !== undefined) {
      listener(this.failure);
      return () => undefined;
    }
    this.ends.add(listener);
    return () => this.ends.delete(listener);
  }

  /** {@link Ended} */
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

  /** {@link Deposed} */
  depose(error: Error): void {
    for (const listener of this.deposals) listener(error);
  }

  faulted(listener: (span: string, failure: Failure) => void): () => void {
    this.faults.add(listener);
    return () => this.faults.delete(listener);
  }

  /** {@link Trace} */
  fault(span: string, failure: Failure): void {
    for (const listener of this.faults) listener(span, failure);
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

  /** {@link Performed} */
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

  /** {@link Phase} */
  report(status: Status): void {
    for (const listener of this.reports) listener(status);
  }

  /** {@link Ticks} */
  turn(tick: RemoteTick): void {
    for (const listener of this.turns) listener(tick);
  }

  /** {@link Migrated} */
  migrate(phase: string, records: number): void {
    for (const listener of this.migrations) listener(phase, records);
  }

  /** {@link Moved} */
  enter(key: string): void {
    for (const enter of this.enters) enter(key);
  }

  /** {@link Providers} */
  hold(provider: number | undefined): void {
    for (const listener of this.holders) listener(provider);
  }

  /** {@link Providers} */
  get providers(): Iterable<number> {
    return this.sources.keys();
  }

  /** {@link Providers} */
  provide(provider: number, source: AuthSource | undefined): void {
    this.sources.set(provider, source);
  }

  /** {@link Providers} */
  retire(provider: number): void {
    this.sources.delete(provider);
  }

  /** {@link Providers} */
  change(provider: number, authenticated: boolean, account: boolean): void {
    this.sources.get(provider)?.change(authenticated, account);
  }

  /** {@link Sourced} */
  async auth(forceRefreshToken: boolean, provider: number): Promise<string | null> {
    const source = this.sources.get(provider);
    if (source === undefined) return null;
    const token = await source.token(forceRefreshToken);
    source.take(token);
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

  /** {@link Sourced} */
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
      // oxlint-disable-next-line eslint/no-restricted-properties -- docs/spec/runtime/port.yaml, Sourced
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
