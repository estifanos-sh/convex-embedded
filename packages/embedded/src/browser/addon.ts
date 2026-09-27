import type { Addon } from "../storage/native";
import { EmbeddedInvariantError } from "../lib/error";
import { Reader } from "../storage/reader";
import { Writer } from "../storage/writer";
import type { WasmInstance } from "./instance";

const encoder = new TextEncoder();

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

  call(request: Uint8Array): Promise<Uint8Array> | Uint8Array {
    const { instance } = this;
    return instance.reply(
      instance.exports.store_call(this.handle, instance.put(request), request.length),
    );
  }

  callSync(request: Uint8Array): Uint8Array {
    const reply = this.call(request);
    if (reply instanceof Promise)
      throw new EmbeddedInvariantError("a synchronous store call was answered later");
    return reply;
  }

  async close(): Promise<void> {
    const reply = await this.instance.reply(this.instance.exports.store_close(this.handle));
    Reader.reply(reply, () => undefined);
  }

  host(handler: (request: Uint8Array) => Promise<Uint8Array>): void {
    this.instance.host(handler);
  }

  /** Runs the replication client as a resident actor, settling once the actor exits. */
  async remoteRun(): Promise<void> {
    const reply = await this.instance.reply(this.instance.exports.remote_run(this.handle));
    Reader.reply(reply, () => undefined);
  }

  /** Offers one socket frame to the actor, answering whether its channel took it. */
  transportFrame(message: string): boolean {
    const bytes = encoder.encode(message);
    const { instance } = this;
    return instance.exports.transport_frame(this.handle, instance.put(bytes), bytes.length) === 1;
  }

  transportClosed(reason: string): void {
    const bytes = encoder.encode(reason);
    const { instance } = this;
    instance.exports.transport_closed(this.handle, instance.put(bytes), bytes.length);
  }

  transportWake(): void {
    this.instance.exports.transport_wake(this.handle);
  }
}
