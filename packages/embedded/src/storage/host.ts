import { EmbeddedOfflineError } from "../lib/error";
import type { HostHandler, Tick, Upload, UploadReply } from "./call";
import { decodeTick } from "./shape";
import type { RemoteStartOptions, RemoteTransportHost } from "./types";

/**
 * What a store calls back on its host: the auth, notify and transport of the remote client it was
 * started with. Before a start, and after its client stops, each call answers as having nothing.
 */
export class Host implements HostHandler {
  private options: RemoteStartOptions | undefined;
  #token: string | null = null;

  start(options: RemoteStartOptions): void {
    this.options = options;
    this.#token = null;
  }

  stop(): void {
    this.options = undefined;
    this.#token = null;
  }

  /** The token the provider last handed the running client, `null` before one or after it stops. */
  get token(): string | null {
    return this.#token;
  }

  async auth(forceRefreshToken: boolean): Promise<string | null> {
    const options = this.options;
    const auth = options?.auth;
    if (auth === undefined)
      throw new EmbeddedOfflineError("the remote client was started without auth");
    const token = (await auth({ forceRefreshToken })) ?? null;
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

  close(socket: number): Promise<void> {
    return this.transport().close({ socket });
  }

  async backoff(): Promise<void> {
    this.transport().backoff();
  }

  async synced(): Promise<void> {
    this.transport().synced();
  }

  upload(upload: Upload): Promise<UploadReply> {
    const { contentType, ...rest } = upload;
    return this.transport().upload({
      ...rest,
      ...(contentType === undefined ? {} : { contentType }),
    });
  }

  download(url: string, stage: number, chunk: number): Promise<number> {
    return this.transport().download({ url, stage, chunk });
  }

  private transport(): RemoteTransportHost {
    const transport = this.options?.transport;
    if (transport === undefined)
      throw new EmbeddedOfflineError("the remote client was started without a transport");
    return transport;
  }
}
