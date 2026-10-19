import { EmbeddedOfflineError } from "../lib/error";
import type { ScheduledJob, Tick, Upload, UploadReply } from "./call";
import { decodeTick } from "./shape";
import type { JobHandler, RemoteStartOptions, RemoteTransportHost, WatchHandler } from "./types";

/**
 * What a store calls back on its host: the auth, notify and transport of the remote client it was
 * started with. Before a start, and after its client stops, each call answers as having nothing.
 */
export class Host {
  private options: RemoteStartOptions | undefined;
  #token: string | null = null;
  private readonly watched = new Map<number, WatchHandler>();
  private readonly moves = new Set<(tables: ReadonlySet<string>) => void>();
  private watches = 0;
  private jobs: JobHandler | undefined;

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

  rerun(watch: number, run: number): void {
    this.watched.get(watch)?.rerun(run);
  }

  publish(watch: number, run: number, at: number): void {
    this.watched.get(watch)?.publish(run, at);
  }

  /** The handler the core's leased jobs go to. */
  running(handler: JobHandler): void {
    this.jobs = handler;
  }

  job(job: ScheduledJob, partition: string): void {
    this.jobs?.run(job, partition);
  }

  moved(listener: (tables: ReadonlySet<string>) => void): () => void {
    this.moves.add(listener);
    return () => this.moves.delete(listener);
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

  async auth(forceRefreshToken: boolean, provider: number): Promise<string | null> {
    const options = this.options;
    const auth = options?.auth;
    if (auth === undefined)
      throw new EmbeddedOfflineError("the remote client was started without auth");
    const token = (await auth({ forceRefreshToken, provider })) ?? null;
    if (this.options === options) this.#token = token;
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
