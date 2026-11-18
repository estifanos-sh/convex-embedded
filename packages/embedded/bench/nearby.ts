import { randomBytes } from "node:crypto";
import { createRequire } from "node:module";

import { Hex } from "../src/lib/digest";
import { record } from "../src/lib/record";
import { getTimerTime, getWallTime } from "../src/lib/time";
import { Writer } from "../src/lib/writer";
import { CallBinding, type CoreInput, type Transport, writeInput } from "../src/storage/call";
import type { Book, Dialed } from "../../../docs/spec/sync/peers.yaml";

/** One report of the addon's endpoint thread. */
interface Heard {
  kind: string;
  key?: Uint8Array;
  addresses?: Uint8Array;
  link?: number;
  dialed?: boolean;
  ended?: string;
}

interface NativeEndpoint {
  readonly key: Uint8Array;
  readonly port: number;
  dial(key: Uint8Array, addresses: Uint8Array, relay: boolean): void;
  close(): void;
}

interface NativeCore {
  call(mono: number, wall: number, request: Uint8Array, tail?: Uint8Array): Uint8Array;
  exchange(mono: number, wall: number, inputs: Uint8Array): Uint8Array;
  close(mono: number, wall: number): void;
}

interface Addon {
  Store: {
    open(path: string, entropy: Uint8Array, mono: number, wall: number): NativeCore;
  };
  Endpoint: {
    open(
      secret: Uint8Array,
      alpn: string,
      relay: string | undefined,
      reports: (heard: Heard) => void,
    ): NativeEndpoint;
  };
}

/** What the check asks a subject: the peer whose key it waits to find, a dial, or the end. */
type Order =
  | { kind: "find"; key: string }
  | { kind: "dial"; key: string; relayOnly: boolean }
  | { kind: "close" };

function decodeOrder(value: unknown): Order | undefined {
  const order = record(value);
  if (order === undefined) return undefined;
  if (order.kind === "close") return { kind: "close" };
  if (typeof order.key !== "string") return undefined;
  if (order.kind === "find") return { kind: "find", key: order.key };
  if (order.kind === "dial" && typeof order.relayOnly === "boolean")
    return { kind: "dial", key: order.key, relayOnly: order.relayOnly };
  return undefined;
}

/** The core's call table over the addon's store, answered at once. */
class Direct implements Transport {
  constructor(private readonly core: NativeCore) {}
  call(request: Uint8Array, tail?: Uint8Array): Promise<Uint8Array> {
    return Promise.resolve(this.core.call(getTimerTime(), getWallTime(), request, tail));
  }
  close(): Promise<void> {
    this.core.close(getTimerTime(), getWallTime());
    return Promise.resolve();
  }
}

/**
 * One device of the `nearby` check: a store over the addon and the addon's endpoint, which
 * advertises on the local network and browses it. What DNS-SD reports goes to the core as
 * `found` and `browsed` ({@link Book}); a dial reads the core's book for the key alone
 * ({@link Dialed}). It reports to the check over the process's channel.
 */
class Subject {
  state: { kind: "open"; seeking?: string } | { kind: "closed" } = { kind: "open" };
  private readonly book: CallBinding;
  private readonly endpoint: NativeEndpoint;

  constructor(
    private readonly core: NativeCore,
    addon: Addon,
    relay: string,
  ) {
    this.book = new CallBinding(new Direct(core));
    this.endpoint = addon.Endpoint.open(randomBytes(32), "convex-embedded/nearby", relay, (heard) =>
      this.heard(heard),
    );
    this.send({ kind: "key", key: Hex.encode(this.endpoint.key), port: this.endpoint.port });
  }

  private send(report: Record<string, unknown>): void {
    process.send?.(report);
  }

  private give(input: CoreInput): void {
    this.core.exchange(
      getTimerTime(),
      getWallTime(),
      Writer.encode((out) => writeInput(out, input)),
    );
  }

  private heard(heard: Heard): void {
    switch (heard.kind) {
      case "browsed":
        this.give({ kind: "browsed" });
        this.send({ kind: "browsed" });
        return;
      case "found": {
        if (heard.key === undefined || heard.addresses === undefined) return;
        this.give({ kind: "found", key: heard.key, addresses: heard.addresses });
        void this.seek();
        return;
      }
      case "opened":
      case "ended":
        this.send({
          kind: heard.kind,
          link: heard.link,
          key: heard.key === undefined ? undefined : Hex.encode(heard.key),
          dialed: heard.dialed,
          ended: heard.ended,
        });
        return;
      case "relayed":
        this.send({ kind: "relayed" });
        return;
      default:
        return;
    }
  }

  /** Reports the sought key once the book holds an address for it. */
  private async seek(): Promise<void> {
    if (this.state.kind !== "open" || this.state.seeking === undefined) return;
    const key = Hex.decode(this.state.seeking);
    if (key === undefined) return;
    const addresses = await this.book.book().read(key);
    if (addresses.length === 0) return;
    this.send({ kind: "found", key: this.state.seeking, addresses: addresses.length / 18 });
    this.state = { kind: "open" };
  }

  async order(order: Order): Promise<void> {
    if (this.state.kind !== "open") return;
    switch (order.kind) {
      case "find":
        this.state = { kind: "open", seeking: order.key };
        await this.seek();
        return;
      case "dial": {
        const key = Hex.decode(order.key);
        if (key === undefined) return;
        const addresses = order.relayOnly ? new Uint8Array(0) : await this.book.book().read(key);
        this.send({ kind: "dialing", addresses: addresses.length / 18 });
        this.endpoint.dial(key, addresses, true);
        return;
      }
      case "close":
        this.state = { kind: "closed" };
        this.endpoint.close();
        await this.book.close();
        process.disconnect?.();
        return;
    }
  }
}

const [addonPath, relay, path] = process.argv.slice(2);
if (addonPath === undefined || relay === undefined || path === undefined) {
  process.exitCode = 2;
} else {
  const required: unknown = createRequire(import.meta.url)(addonPath);
  const addon = required as Addon;
  const core = addon.Store.open(path, randomBytes(32), getTimerTime(), getWallTime());
  const subject = new Subject(core, addon, relay);
  process.on("message", (message) => {
    const order = decodeOrder(message);
    if (order !== undefined) void subject.order(order);
  });
}
