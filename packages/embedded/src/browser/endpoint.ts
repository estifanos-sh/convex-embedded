import { EmbeddedError } from "../lib/error";
import { getTimerTime } from "../lib/time";
import { Writer } from "../lib/writer";
import type { Reader } from "../lib/reader";
import { reply } from "../storage/call";
import type { WasmInstance } from "./instance";
import type { Dialed } from "../../../../docs/spec/sync/peers.yaml";

/** The WebSocket subprotocol an iroh relay answers its clients under. */
const PROTOCOL = "iroh-relay-v2";

const ENDED = ["closed", "idle", "refused", "lost"] as const;
const DOWN = ["address", "tls", "upgrade", "version", "framing", "denied", "closed", "socket"];

/** What the endpoint reported, in order. */
export type Heard =
  /** A link's handshake completed and the peer's key is proven. */
  | { kind: "opened"; link: number; key: Uint8Array; dialed: boolean }
  /** Bytes of a link's stream, in order, a view of the exchange's answer. */
  | { kind: "received"; link: number; bytes: Uint8Array }
  /** A link's stream takes bytes again after refusing some. */
  | { kind: "writable"; link: number }
  | { kind: "ended"; link: number; ended: (typeof ENDED)[number] }
  /** A dial's link, or none when the key cannot be dialed. */
  | { kind: "dialed"; key: Uint8Array; link: number | undefined }
  /** The relay's handshake completed on its socket. */
  | { kind: "relayed" }
  /** The relay's socket failed, and why. */
  | { kind: "down"; down: string };

type EndpointState =
  | { kind: "open"; socket: WebSocket | undefined; wake: ReturnType<typeof setTimeout> | undefined }
  | { kind: "closed" };

/**
 * The browser module's endpoint on this worker, relayed only: its relay's frames ride a WebSocket
 * of the worker's, one binary message a frame, and links are dialed by key through it
 * ({@link Dialed}). Every wait ends on an event: the socket's open, message and close, the network
 * coming up or going down, the page becoming visible, a dial. The module names the one instant it
 * wakes at: QUIC's deadline, or the end of Convex's reconnect wait for the relay's socket.
 */
export class Endpoint {
  state: EndpointState = { kind: "open", socket: undefined, wake: undefined };
  private readonly orders = new Writer(64);
  private exchanging = false;

  private constructor(
    private readonly instance: WasmInstance,
    private readonly handle: number,
    readonly key: Uint8Array,
    private readonly relay: string | undefined,
    private readonly heard: (heard: Heard) => void,
  ) {}

  /**
   * Opens an endpoint under the Ed25519 `secret`, speaking `alpn`, reachable through `relay`,
   * and dials the relay while `online`.
   */
  static open(
    instance: WasmInstance,
    secret: Uint8Array,
    alpn: string,
    relay: string | undefined,
    online: boolean,
    heard: (heard: Heard) => void,
  ): Endpoint {
    const request = new Writer();
    request.raw(secret);
    request.str(alpn);
    if (relay === undefined) request.byte(0);
    else {
      request.byte(1);
      request.str(relay);
    }
    const bytes = request.finish();
    const [handle, key] = reply(
      instance.reply(
        instance.exports.endpoint_open(instance.put(bytes), bytes.length, getTimerTime()),
      ),
      (input) => [input.u32(), input.take(32).slice()] as const,
    );
    const endpoint = new Endpoint(instance, handle, key, relay, heard);
    endpoint.network(online);
    return endpoint;
  }

  /** Dials `key` through the relay; its `dialed` names the link. */
  dial(key: Uint8Array): void {
    this.orders.byte(0);
    this.orders.raw(key);
    this.exchange();
  }

  /** Writes `bytes` to `link`'s stream, as much as its flow control takes. */
  send(link: number, bytes: Uint8Array): void {
    this.orders.byte(1);
    this.orders.u32(link);
    this.orders.bytes(bytes);
    this.exchange();
  }

  /** Ends `link`, whose `ended` follows. */
  end(link: number): void {
    this.orders.byte(2);
    this.orders.u32(link);
    this.exchange();
  }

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

  /** Ends the endpoint, every link with it, and lets go of its socket. */
  close(): void {
    const { state } = this;
    if (state.kind === "closed") return;
    this.state = { kind: "closed" };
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
    const dial = input.bool();
    const drop = input.bool();
    if (drop && state.socket !== undefined) {
      Endpoint.release(state.socket);
      state.socket = undefined;
    }
    if (dial) state.socket = this.connect();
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
    for (const one of heard) this.heard(one);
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
        return { kind: "received", link: input.u32(), bytes: input.bytes() };
      case 2:
        return { kind: "writable", link: input.u32() };
      case 3:
        return { kind: "ended", link: input.u32(), ended: ENDED[input.byte()] ?? "lost" };
      case 4: {
        const key = input.take(32).slice();
        return { kind: "dialed", key, link: input.bool() ? input.u32() : undefined };
      }
      case 5:
        return { kind: "relayed" };
      case 6:
        return { kind: "down", down: DOWN[input.byte()] ?? "socket" };
      default:
        throw new EmbeddedError("EMBEDDED_INVARIANT", "the endpoint answered an unknown event");
    }
  }

  /** The relay's WebSocket at its `/relay`, each of whose events reaches the module at once. */
  private connect(): WebSocket | undefined {
    if (this.relay === undefined) return undefined;
    const url = new URL(this.relay);
    url.protocol = url.protocol === "https:" || url.protocol === "wss:" ? "wss:" : "ws:";
    url.pathname = "/relay";
    const socket = new WebSocket(url, PROTOCOL);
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
