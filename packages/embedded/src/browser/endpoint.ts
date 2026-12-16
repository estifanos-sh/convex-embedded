import { EmbeddedError } from "../lib/error";
import { getTimerTime } from "../lib/time";
import { Writer } from "../lib/writer";
import type { Reader } from "../lib/reader";
import { reply } from "../storage/call";
import type { WasmAddon } from "./addon";
import type { WasmInstance } from "./instance";
import type { EndpointCounts, NativeEndpoint } from "../storage/peer";
import type { Dialed, Gated, Observed, Room } from "../../../../docs/spec/sync/peers.yaml";
import type { Slot } from "../../../../docs/spec/sync/keys.yaml";
import type { Relayed } from "../../../../docs/spec/runtime/browser.yaml";

/** {@link Relayed} */
export type Heard =
  /** {@link Relayed} */
  | { kind: "opened"; link: number; key: Uint8Array; dialed: boolean }
  /** {@link Relayed} */
  | { kind: "received"; link: number; channel: number; bytes: Uint8Array }
  /** {@link Relayed} */
  | { kind: "writable"; link: number; channel: number }
  /** {@link Relayed} {@link Room} */
  | { kind: "channeled"; link: number; channel: number | undefined; opened: boolean }
  /** {@link Relayed} {@link Gated} */
  | { kind: "ended"; link: number; ended: string }
  /** {@link Relayed} {@link Dialed} */
  | { kind: "dialed"; key: Uint8Array; link: number | undefined }
  /** {@link Relayed} */
  | { kind: "relayed" }
  /** {@link Relayed} */
  | { kind: "down"; down: string };

type EndpointState =
  | {
      kind: "open";
      socket: WebSocket | undefined;
      wake: ReturnType<typeof setTimeout> | undefined;
      unlisten: () => void;
    }
  | { kind: "closed" };

/** {@link Relayed} {@link Dialed} */
export class Endpoint implements NativeEndpoint {
  state: EndpointState = {
    kind: "open",
    socket: undefined,
    wake: undefined,
    unlisten: () => undefined,
  };
  private readonly orders = new Writer(64);
  private exchanging = false;

  private constructor(
    private readonly instance: WasmInstance,
    private readonly handle: number,
    readonly key: Uint8Array,
    private readonly heard: (heard: Heard) => void,
  ) {}

  /** {@link Relayed} {@link Slot} {@link Gated} */
  static open(
    store: WasmAddon,
    runtime: { contract: string; schema: string },
    relay: { url: string; token?: string } | undefined,
    heard: (heard: Heard) => void,
  ): Endpoint {
    const { instance } = store;
    const request = new Writer();
    request.u32(store.handle);
    request.str(runtime.contract);
    request.str(runtime.schema);
    for (const text of [relay?.url, relay?.token]) {
      if (text === undefined) request.byte(0);
      else {
        request.byte(1);
        request.str(text);
      }
    }
    const bytes = request.finish();
    const [handle, key] = reply(
      instance.reply(
        instance.exports.endpoint_open(instance.put(bytes), bytes.length, getTimerTime()),
      ),
      (input) => [input.u32(), input.take(32).slice()] as const,
    );
    const endpoint = new Endpoint(instance, handle, key, heard);
    const moved = () => endpoint.network(navigator.onLine);
    addEventListener("online", moved);
    addEventListener("offline", moved);
    if (endpoint.state.kind === "open")
      endpoint.state.unlisten = () => {
        removeEventListener("online", moved);
        removeEventListener("offline", moved);
      };
    endpoint.network(navigator.onLine);
    return endpoint;
  }

  /** {@link Relayed} {@link Dialed} */
  dial(key: Uint8Array): void {
    this.orders.byte(0);
    this.orders.raw(key);
    this.exchange();
  }

  /** {@link Relayed} */
  send(link: number, channel: number, bytes: Uint8Array): void {
    this.orders.byte(1);
    this.orders.u32(link);
    this.orders.u32(channel);
    this.orders.bytes(bytes);
    this.exchange();
  }

  /** {@link Relayed} {@link Room} */
  channel(link: number): void {
    this.orders.byte(9);
    this.orders.u32(link);
    this.exchange();
  }

  /** {@link Relayed} */
  closeLink(link: number): void {
    this.orders.byte(2);
    this.orders.u32(link);
    this.exchange();
  }

  /** {@link Relayed} {@link Gated} */
  refuse(link: number, reason: string): void {
    this.orders.byte(8);
    this.orders.u32(link);
    this.orders.str(reason);
    this.exchange();
  }

  /** {@link Relayed} {@link Dialed} */
  browse(): void {}

  /** {@link Relayed} */
  network(online: boolean): void {
    this.orders.byte(6);
    this.orders.bool(online);
    this.exchange();
  }

  /** {@link Relayed} */
  visible(): void {
    this.orders.byte(7);
    this.exchange();
  }

  /** {@link Relayed} {@link Observed} */
  counts(): EndpointCounts {
    return reply(
      this.instance.reply(this.instance.exports.endpoint_counts(this.handle)),
      (input) => ({
        opened: input.f64(),
        ended: input.f64(),
        datagramsIn: input.f64(),
        datagramsOut: input.f64(),
        bytesIn: input.f64(),
        bytesOut: input.f64(),
        relayIn: input.f64(),
        relayOut: input.f64(),
        direct: input.f64(),
        rounds: input.f64(),
        reflexive: input.f64(),
      }),
    );
  }

  /** {@link Relayed} */
  close(): void {
    const { state } = this;
    if (state.kind === "closed") return;
    this.state = { kind: "closed" };
    state.unlisten();
    if (state.wake !== undefined) clearTimeout(state.wake);
    const answer = this.instance.reply(
      this.instance.exports.endpoint_close(this.handle, getTimerTime()),
    );
    reply(answer, (input) => {
      input.bool();
      if (input.bool()) {
        input.u32();
        input.str();
        input.str();
      }
      for (let events = input.count(); events > 0; events--) Endpoint.event(input);
      for (let messages = input.count(); messages > 0; messages--) {
        const message = input.bytes();
        if (state.socket?.readyState === WebSocket.OPEN) state.socket.send(message);
      }
      if (input.bool()) input.f64();
    });
    if (state.socket !== undefined) Endpoint.release(state.socket);
  }

  /** {@link Relayed} */
  private exchange(): void {
    if (this.exchanging) return;
    this.exchanging = true;
    try {
      while (this.state.kind === "open") {
        const bytes = this.orders.finish();
        const block = this.instance.put(bytes);
        const length = bytes.length;
        this.orders.clear();
        const answer = this.instance.reply(
          this.instance.exports.endpoint_exchange(this.handle, block, length, getTimerTime()),
        );
        reply(answer, (input) => this.perform(input));
        if (this.orders.finish().length === 0) return;
      }
    } finally {
      this.exchanging = false;
    }
  }

  private perform(input: Reader): void {
    const state = this.state;
    if (state.kind === "closed") return;
    const drop = input.bool();
    const dial = input.bool()
      ? { socket: input.u32(), url: input.str(), protocol: input.str() }
      : undefined;
    if (drop && state.socket !== undefined) {
      Endpoint.release(state.socket);
      state.socket = undefined;
    }
    if (dial !== undefined) state.socket = this.connect(dial.socket, dial.url, dial.protocol);
    const heard: Heard[] = [];
    for (let events = input.count(); events > 0; events--) heard.push(Endpoint.event(input));
    for (let messages = input.count(); messages > 0; messages--) {
      const message = input.bytes();
      if (state.socket?.readyState === WebSocket.OPEN) state.socket.send(message);
    }
    const wake = input.bool() ? input.f64() : undefined;
    if (state.wake !== undefined) clearTimeout(state.wake);
    state.wake =
      wake === undefined
        ? undefined
        : setTimeout(
            () => {
              if (this.state.kind !== "open") return;
              this.state.wake = undefined;
              this.exchange();
            },
            Math.max(0, Math.ceil(wake - getTimerTime())),
          );
    for (const one of heard) {
      if (this.state.kind === "closed") return;
      this.heard(one);
    }
  }

  private static event(input: Reader): Heard {
    switch (input.byte()) {
      case 0:
        return {
          kind: "opened",
          link: input.u32(),
          key: input.take(32).slice(),
          dialed: input.bool(),
        };
      case 1:
        return { kind: "received", link: input.u32(), channel: input.u32(), bytes: input.bytes() };
      case 2:
        return { kind: "writable", link: input.u32(), channel: input.u32() };
      case 3:
        return { kind: "ended", link: input.u32(), ended: input.str() };
      case 4: {
        const key = input.take(32).slice();
        return { kind: "dialed", key, link: input.bool() ? input.u32() : undefined };
      }
      case 5:
        return { kind: "relayed" };
      case 6:
        return { kind: "down", down: input.str() };
      case 7: {
        const link = input.u32();
        const channel = input.bool() ? input.u32() : undefined;
        return { kind: "channeled", link, channel, opened: input.bool() };
      }
      default:
        throw new EmbeddedError("EMBEDDED_INVARIANT", "the endpoint answered an unknown event");
    }
  }

  /** {@link Relayed} {@link Dialed} */
  private connect(id: number, url: string, protocol: string): WebSocket | undefined {
    let socket: WebSocket;
    try {
      socket = new WebSocket(url, protocol);
    } catch {
      this.orders.byte(5);
      this.orders.u32(id);
      return undefined;
    }
    socket.binaryType = "arraybuffer";
    socket.onopen = () => {
      this.orders.byte(3);
      this.orders.u32(id);
      this.orders.str(socket.protocol);
      this.exchange();
    };
    socket.onmessage = (event: MessageEvent<unknown>) => {
      if (!(event.data instanceof ArrayBuffer)) return;
      this.orders.byte(4);
      this.orders.u32(id);
      this.orders.bytes(new Uint8Array(event.data));
      this.exchange();
    };
    socket.onclose = () => {
      this.orders.byte(5);
      this.orders.u32(id);
      this.exchange();
    };
    return socket;
  }

  private static release(socket: WebSocket): void {
    socket.onopen = null;
    socket.onmessage = null;
    socket.onclose = null;
    socket.close();
  }
}
