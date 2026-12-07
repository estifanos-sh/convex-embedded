import { WasmAddon } from "../../src/browser/addon";
import { Endpoint, type Heard } from "../../src/browser/endpoint";
import { Cold } from "../../src/browser/cold";
import { Icu } from "../../src/browser/icu";
import { WasmInstance } from "../../src/browser/instance";
import { Opfs } from "../../src/browser/opfs";
import { Program } from "../../src/browser/program";
import { BrowserSlot } from "../../src/browser/slot";
import { Wasi } from "../../src/browser/wasi";
import { Hex } from "../../src/lib/digest";
import { getTimerTime, getWallTime } from "../../src/lib/time";
import { NativeStore } from "../../src/storage/native";
import { Keying } from "../keying";
import { DEPLOYMENT, NEARBY, type Runtime } from "../spoken";
import type { Dialed } from "../../../../docs/spec/sync/peers.yaml";

/** What the page hands the worker, from the check's process. */
export type Order =
  | { kind: "open"; relay: string; token?: string; runtime: Runtime }
  | { kind: "dial"; key: string }
  | { kind: "echo" }
  | { kind: "heap" }
  | { kind: "visible" }
  | { kind: "reentry"; relay: string }
  | { kind: "close" };

/** The counting allocator's readings, when the module was built with `--heap`. */
interface Heap {
  read(): { allocated: number; blocks: number };
}

/**
 * One browser device of the `nearby` check: the browser module on a dedicated worker, as the
 * product's worker instantiates it, a store under it whose device key its endpoints open under,
 * and its endpoint relayed only, dialing by key ({@link Dialed}).
 * With `echo` it writes back every byte a link receives, for the stock peers of the allocation
 * rows.
 */
class Device {
  private endpoint: Endpoint | undefined;
  private echo = false;
  private frames = 0;

  constructor(
    private readonly store: WasmAddon,
    private readonly heap: Heap | undefined,
  ) {}

  static async open(): Promise<Device> {
    const program = new Program(
      await Program.compile(new URL("/module/index.wasm", location.origin)),
      new URL("/module/icu.wasm", location.origin),
      new URL("/module/cold.bin", location.origin),
    );
    const memory = new WebAssembly.Memory({
      initial: Math.min(program.icu.pages, Program.MAX_MEMORY_PAGES),
      maximum: Program.MAX_MEMORY_PAGES,
    });
    const wasi = new Wasi(memory, (_fd, line) => console.error(line));
    const opfs = new Opfs();
    const icu = new Icu(program, opfs, memory, wasi);
    const cold = new Cold(program, opfs);
    const raw = await WebAssembly.instantiate(program.module, {
      env: { ...opfs.imports(memory), memory },
      icu: icu.imports(program.module),
      wasi_snapshot_preview1: wasi.imports(),
    });
    icu.attach(raw.exports);
    cold.attach(raw.exports);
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
    const path = `relayed-${crypto.randomUUID().slice(0, 8)}`;
    await opfs.database(path);
    await opfs.install(path, [program.cold], instance);
    const slot = new BrowserSlot(path);
    const key = await NativeStore.key(slot, path);
    const store = WasmAddon.open(
      instance,
      path,
      crypto.getRandomValues(new Uint8Array(32)),
      key,
      getTimerTime(),
      getWallTime(),
    );
    key.fill(0);
    await new Keying(slot, DEPLOYMENT, store.room).run((inputs) =>
      store.exchange(getTimerTime(), getWallTime(), inputs),
    );
    return new Device(store, heap);
  }

  order(order: Order): void {
    switch (order.kind) {
      case "open": {
        this.endpoint = Endpoint.open(
          this.store,
          order.runtime,
          { url: order.relay, token: order.token },
          (heard) => this.heard(heard),
        );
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
      case "reentry":
        this.reentry(order.relay);
        return;
      case "close":
        this.endpoint?.close();
        return;
    }
  }

  /**
   * The endpoint's re-entrancy: dials a listener queues reach the module in the next exchange of
   * the same task, before the dial that heard them returns; a `close()` in a listener hears
   * nothing after it; and a socket the browser refuses to construct leaves the relay down, so the
   * page becoming visible dials it again, and that socket reaches the relay.
   */
  private reentry(relay: string): void {
    const keys = [1, 2, 3].map((byte) => new Uint8Array(32).fill(byte));
    const dialed: number[] = [];
    let closed = false;
    let afterClose = 0;
    const queued: Endpoint = Endpoint.open(this.store, NEARBY, undefined, (heard) => {
      if (closed) afterClose += 1;
      if (heard.kind !== "dialed") return;
      dialed.push(heard.key[0] ?? 0);
      if (heard.key[0] === 1) {
        queued.dial(keys[1] ?? new Uint8Array(32));
        queued.dial(keys[2] ?? new Uint8Array(32));
      } else if (heard.key[0] === 2) {
        closed = true;
        queued.close();
      }
    });
    queued.dial(keys[0] ?? new Uint8Array(32));
    const inTask = dialed.join(",");
    const Socket = globalThis.WebSocket;
    let constructed = 0;
    globalThis.WebSocket = class extends Socket {
      constructor(url: string | URL, protocols?: string | string[]) {
        constructed += 1;
        if (constructed === 1) throw new DOMException("refused by the check", "SecurityError");
        super(url, protocols);
      }
    };
    let threw = false;
    let refused: Endpoint | undefined;
    try {
      refused = Endpoint.open(this.store, NEARBY, { url: relay }, (heard) => {
        if (heard.kind === "relayed") {
          postMessage({ kind: "reentry", relayed: true });
          refused?.close();
        }
      });
    } catch {
      threw = true;
    }
    refused?.visible();
    globalThis.WebSocket = Socket;
    postMessage({
      kind: "reentry",
      inTask,
      afterClose,
      threw,
      redialed: constructed === 2,
    });
  }

  private heard(heard: Heard): void {
    switch (heard.kind) {
      case "received":
        this.frames += 1;
        if (this.echo) this.endpoint?.send(heard.link, heard.channel, heard.bytes);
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
    (error: unknown) => {
      console.error(`the device did not open: ${String(error)}`);
      postMessage({ kind: "failed", error: String(error) });
    },
  );
});
