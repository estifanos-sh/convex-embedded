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

/** What the endpoint reported, in order. */
export type Heard =
  /** A link's handshake completed and the peer's key is proven. */
  | { kind: "opened"; link: number; key: Uint8Array; dialed: boolean }
  /** Bytes of one of a link's streams, 0 the principal one, in order, a view of the exchange's
   * answer. */
  | { kind: "received"; link: number; channel: number; bytes: Uint8Array }
  /** One of a link's streams took every byte it was handed: it takes its next bytes. */
  | { kind: "writable"; link: number; channel: number }
  /** A room's stream on a link ({@link Room}): one `channel` asked (`opened`), none where the link
   * took no more, or one the peer opened. */
  | { kind: "channeled"; link: number; channel: number | undefined; opened: boolean }
  /**
   * A link ended; `ended` is the endpoint's name for why (`endpoint::Ended`), a refusal's being
   * its `EMBEDDED_PEER_REFUSED` reason.
   */
  | { kind: "ended"; link: number; ended: string }
  /** A dial's link, or none when the key cannot be dialed. */
  | { kind: "dialed"; key: Uint8Array; link: number | undefined }
  /** The relay's handshake completed on its socket. */
  | { kind: "relayed" }
  /** The relay's socket failed; `down` is the endpoint's name for why (`endpoint::Down`). */
  | { kind: "down"; down: string };

type EndpointState =
  | {
      kind: "open";
      socket: WebSocket | undefined;
      wake: ReturnType<typeof setTimeout> | undefined;
      unlisten: () => void;
    }
  | { kind: "closed" };

/**
 * The browser module's endpoint on this worker, relayed only: its relay's frames ride a WebSocket
 * of the worker's, one binary message a frame, and links are dialed by key through it
 * ({@link Dialed}), so a dial's addresses are never read and there is no local network to browse.
 * Every wait ends on an event: the socket's open, message and close, the network coming up or
 * going down, the page becoming visible, a dial. The module names the one instant it wakes at:
 * QUIC's deadline, or the end of Convex's reconnect wait for the relay's socket.
 */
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

  /**
   * Opens an endpoint under the device key `store`'s secret slot holds ({@link Slot}), once its
   * host's `device` names it, speaking the runtime of wire contract `contract` and schema `schema`
   * ({@link Gated}), reachable through `relay` and admitted there by its `token`, and dials the
   * relay while the worker's network is up, told each time it comes up or goes down.
   */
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

  /** Dials `key` through the relay; its `dialed` names the link. */
  dial(key: Uint8Array): void {
    this.orders.byte(0);
    this.orders.raw(key);
    this.exchange();
  }

  /**
   * Writes `bytes` to `link`'s stream `channel` behind any still waiting for it; what its flow
   * control does not take waits in the module, and `writable` follows once the stream took all of
   * it.
   */
  send(link: number, channel: number, bytes: Uint8Array): void {
    this.orders.byte(1);
    this.orders.u32(link);
    this.orders.u32(channel);
    this.orders.bytes(bytes);
    this.exchange();
  }

  /** Opens a room's stream on `link` ({@link Room}); its `channeled` names it. */
  channel(link: number): void {
    this.orders.byte(9);
    this.orders.u32(link);
    this.exchange();
  }

  /** Ends `link`, whose `ended` follows. */
  closeLink(link: number): void {
    this.orders.byte(2);
    this.orders.u32(link);
    this.exchange();
  }

  /**
   * Ends `link` with the `EMBEDDED_PEER_REFUSED` reason `reason` as its close code
   * ({@link Gated}); a reason the module does not name ends it plainly.
   */
  refuse(link: number, reason: string): void {
    this.orders.byte(8);
    this.orders.u32(link);
    this.orders.str(reason);
    this.exchange();
  }

  /** A browser has no local network to browse: its book holds no address ({@link Dialed}). */
  browse(): void {}

  /** The device's network hint: up dials a relay socket that is down, down lets it go. */
  network(online: boolean): void {
    this.orders.byte(6);
    this.orders.bool(online);
    this.exchange();
  }

  /** The page became visible: a relay socket that is down is dialed now. */
  visible(): void {
    this.orders.byte(7);
    this.exchange();
  }

  /** What the module's endpoint counted, read only when a `peers` report moved ({@link Observed}). */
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

  /** Ends the endpoint, every link with it, and lets go of its socket. */
  close(): void {
    const { state } = this;
    if (state.kind === "closed") return;
    this.state = { kind: "closed" };
    state.unlisten();
    if (state.wake !== undefined) clearTimeout(state.wake);
    if (state.socket !== undefined) Endpoint.release(state.socket);
    this.instance.reply(this.instance.exports.endpoint_close(this.handle));
  }

  /**
   * Hands the module the orders queued and performs what it answers. A listener's orders queue
   * behind the answer it hears and go in the next exchange of the same task.
   */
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
    const dial = input.bool() ? { url: input.str(), protocol: input.str() } : undefined;
    if (drop && state.socket !== undefined) {
      Endpoint.release(state.socket);
      state.socket = undefined;
    }
    if (dial !== undefined) state.socket = this.connect(dial.url, dial.protocol);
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

  /**
   * The relay's WebSocket at `url` under the subprotocol the module names, each of whose events
   * reaches the module at once. A socket the
   * browser refuses to open (a blocked port, an insecure URL under a secure page) is closed at
   * once, so the module never waits on its open.
   */
  private connect(url: string, protocol: string): WebSocket | undefined {
    let socket: WebSocket;
    try {
      socket = new WebSocket(url, protocol);
    } catch {
      this.orders.byte(5);
      return undefined;
    }
    socket.binaryType = "arraybuffer";
    const live = (): boolean => this.state.kind === "open" && this.state.socket === socket;
    socket.onopen = () => {
      if (!live()) return;
      this.orders.byte(3);
      this.orders.str(socket.protocol);
      this.exchange();
    };
    socket.onmessage = (event: MessageEvent<unknown>) => {
      if (!live() || !(event.data instanceof ArrayBuffer)) return;
      this.orders.byte(4);
      this.orders.bytes(new Uint8Array(event.data));
      this.exchange();
    };
    socket.onclose = () => {
      if (!live() || this.state.kind !== "open") return;
      this.state.socket = undefined;
      this.orders.byte(5);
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
