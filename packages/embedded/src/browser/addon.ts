import type { Addon } from "../storage/native";
import { Reader } from "../lib/reader";
import { Writer } from "../lib/writer";
import type { WasmInstance } from "./instance";

/** One store the browser module has open, under the handle it answered. */
export class WasmAddon implements Addon {
  private constructor(
    private readonly instance: WasmInstance,
    private readonly handle: number,
  ) {}

  static open(
    instance: WasmInstance,
    name: string,
    selectorKey?: string,
    defaultIdentityKey?: string,
  ): WasmAddon {
    const request = new Writer();
    request.str(name);
    for (const key of [selectorKey, defaultIdentityKey]) {
      if (key === undefined) request.byte(0);
      else {
        request.byte(1);
        request.str(key);
      }
    }
    const bytes = request.finish();
    const handle = Reader.reply(
      instance.take(instance.exports.store_open(instance.put(bytes), bytes.length)) ??
        new Uint8Array(),
      (input) => input.u32(),
    );
    return new WasmAddon(instance, handle);
  }

  call(request: Uint8Array, tail?: Uint8Array): Promise<Uint8Array> | Uint8Array {
    const { instance } = this;
    const length = request.length + (tail?.length ?? 0);
    return instance.reply(
      instance.exports.store_call(this.handle, instance.put(request, tail), length),
    );
  }

  async close(): Promise<void> {
    const reply = await this.instance.reply(this.instance.exports.store_close(this.handle));
    Reader.reply(reply, () => undefined);
  }

  host(handler: (request: Uint8Array) => Promise<Uint8Array>): void {
    this.instance.host(handler);
  }

  /** The module answers no call by ticket: a reply it settles later reaches its host queue. */
  settle(): void {}

  /** Hands `owing` each maintenance step the store's commits owe, in frames. */
  due(owing: (frames: number) => void): void {
    this.instance.due(owing);
  }

  /** Settles once the replication driver has ended, with the error it ended with. */
  async remoteRun(): Promise<void> {
    const reply = await this.instance.reply(this.instance.exports.remote_run(this.handle));
    Reader.reply(reply, () => undefined);
  }

  /**
   * Queues one frame of `socket` for the driver now, resolving once the driver took it, or
   * `false` once the driver has ended.
   */
  async transportFrame(socket: number, message: string): Promise<boolean> {
    const { instance } = this;
    const { block, length } = instance.putText(message);
    const reply = await instance.reply(
      instance.exports.transport_frame(this.handle, socket, block, length),
    );
    return Reader.reply(reply, (input) => input.bool());
  }

  transportClosed(socket: number, reason: string): void {
    const { instance } = this;
    const { block, length } = instance.putText(reason);
    instance.exports.transport_closed(this.handle, socket, block, length);
  }

  /** The reconnect clock fired. */
  transportRetry(): void {
    this.instance.exports.transport_retry(this.handle);
  }
}
