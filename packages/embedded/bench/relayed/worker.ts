import { Endpoint, type Heard } from "../../src/browser/endpoint";
import { Icu } from "../../src/browser/icu";
import { WasmInstance } from "../../src/browser/instance";
import { Opfs } from "../../src/browser/opfs";
import { Program } from "../../src/browser/program";
import { Wasi } from "../../src/browser/wasi";
import { Hex } from "../../src/lib/digest";
import type { Dialed } from "../../../../docs/spec/sync/peers.yaml";

/** What the page hands the worker, from the check's process. */
export type Order =
  | { kind: "open"; relay: string; alpn: string }
  | { kind: "dial"; key: string }
  | { kind: "echo" }
  | { kind: "heap" }
  | { kind: "visible" }
  | { kind: "close" };

/** The counting allocator's readings, when the module was built with `--heap`. */
interface Heap {
  read(): { allocated: number; blocks: number };
}

/**
 * One browser device of the `nearby` check: the browser module on a dedicated worker, as the
 * product's worker instantiates it, and its endpoint relayed only, dialing by key ({@link Dialed}).
 * With `echo` it writes back every byte a link receives, for the stock peers of the allocation
 * rows.
 */
class Device {
  private endpoint: Endpoint | undefined;
  private echo = false;
  private frames = 0;

  constructor(
    private readonly instance: WasmInstance,
    private readonly heap: Heap | undefined,
  ) {}

  static async open(): Promise<Device> {
    const program = new Program(
      await WebAssembly.compileStreaming(fetch("/module/index.wasm")),
      await Program.icu(new URL("/module/icu.wasm", location.origin)),
    );
    const memory = new WebAssembly.Memory({
      initial: Math.min(program.icu.pages, Program.MAX_MEMORY_PAGES),
      maximum: Program.MAX_MEMORY_PAGES,
    });
    const wasi = new Wasi(memory, (_fd, line) => console.error(line));
    const icu = new Icu(program.icu.module, memory, wasi);
    const raw = await WebAssembly.instantiate(program.module, {
      env: { ...new Opfs().imports(memory), memory },
      icu: icu.imports(program.module),
      wasi_snapshot_preview1: wasi.imports(),
    });
    icu.attach(raw.exports);
    const initialize = raw.exports._initialize;
    if (typeof initialize === "function") Reflect.apply(initialize, undefined, []);
    const instance = WasmInstance.decode(raw, memory);
    const read = raw.exports.heap_read;
    const heap =
      typeof read === "function"
        ? {
            read: () => {
              const reply = instance.take(Number(Reflect.apply(read, undefined, [])));
              const view = new DataView((reply ?? new Uint8Array(32)).buffer);
              return {
                allocated: Number(view.getBigUint64(0, true)),
                blocks: Number(view.getBigUint64(8, true)),
              };
            },
          }
        : undefined;
    return new Device(instance, heap);
  }

  order(order: Order): void {
    switch (order.kind) {
      case "open": {
        const secret = crypto.getRandomValues(new Uint8Array(32));
        this.endpoint = Endpoint.open(
          this.instance,
          secret,
          order.alpn,
          order.relay,
          navigator.onLine,
          (heard) => this.heard(heard),
        );
        addEventListener("online", () => this.endpoint?.network(true));
        addEventListener("offline", () => this.endpoint?.network(false));
        postMessage({
          kind: "key",
          key: Hex.encode(this.endpoint.key),
          heap: this.heap !== undefined,
        });
        return;
      }
      case "dial": {
        const key = Hex.decode(order.key);
        if (key !== undefined) this.endpoint?.dial(key);
        return;
      }
      case "echo":
        this.echo = true;
        return;
      case "heap":
        postMessage({ kind: "heap", frames: this.frames, ...this.heap?.read() });
        return;
      case "visible":
        this.endpoint?.visible();
        return;
      case "close":
        this.endpoint?.close();
        return;
    }
  }

  private heard(heard: Heard): void {
    switch (heard.kind) {
      case "received":
        this.frames += 1;
        if (this.echo) this.endpoint?.send(heard.link, heard.bytes);
        return;
      case "opened":
        postMessage({ ...heard, key: Hex.encode(heard.key) });
        return;
      case "dialed":
        postMessage({ ...heard, key: Hex.encode(heard.key) });
        return;
      case "writable":
        return;
      default:
        postMessage(heard);
    }
  }
}

const opened = Device.open();
addEventListener("message", (event: MessageEvent<Order>) => {
  opened.then(
    (device) => device.order(event.data),
    (error: unknown) => postMessage({ kind: "failed", error: String(error) }),
  );
});
