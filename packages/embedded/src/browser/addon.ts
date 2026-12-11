import type { CoreAddon } from "../storage/loop";
import { reply } from "../storage/call";
import { Writer } from "../lib/writer";
import type { WasmInstance } from "./instance";
import { WasmRoom } from "./room";
import type { Instantiated } from "../../../../docs/spec/runtime/browser.yaml";

/** {@link Instantiated} */
export class WasmAddon implements CoreAddon {
  readonly room: WasmRoom;

  private constructor(
    readonly instance: WasmInstance,
    /** {@link Instantiated} */
    readonly handle: number,
  ) {
    this.room = new WasmRoom(instance);
  }

  static open(
    instance: WasmInstance,
    name: string,
    entropy: Uint8Array,
    key: Uint8Array,
    monoMs: number,
    wallMs: number,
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
    request.bytes(entropy);
    request.bytes(key);
    const bytes = request.finish();
    try {
      const handle = reply(
        instance.reply(
          instance.exports.core_open(instance.put(bytes), bytes.length, monoMs, wallMs),
        ),
        (input) => input.u32(),
      );
      return new WasmAddon(instance, handle);
    } finally {
      bytes.fill(0);
    }
  }

  call(monoMs: number, wallMs: number, request: Uint8Array, tail?: Uint8Array): Uint8Array {
    const { instance } = this;
    const length = request.length + (tail?.length ?? 0);
    return instance.reply(
      instance.exports.core_call(this.handle, instance.put(request, tail), length, monoMs, wallMs),
    );
  }

  exchange(monoMs: number, wallMs: number, inputs: Uint8Array<ArrayBuffer>): Uint8Array {
    const { instance } = this;
    return instance.reply(
      instance.exports.core_exchange(
        this.handle,
        this.room.at(inputs),
        inputs.length,
        monoMs,
        wallMs,
      ),
    );
  }

  close(monoMs: number, wallMs: number): void {
    this.room.close();
    reply(
      this.instance.reply(this.instance.exports.core_close(this.handle, monoMs, wallMs)),
      () => undefined,
    );
  }
}
