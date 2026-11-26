import { randomBytes } from "node:crypto";
import { createRequire } from "node:module";

import { Hex } from "../src/lib/digest";
import { record } from "../src/lib/record";
import { getTimerTime, getWallTime } from "../src/lib/time";
import { Writer } from "../src/lib/writer";
import { FileSlot } from "../src/node/slot";
import {
  CallBinding,
  type CoreEffect,
  type CoreInput,
  readEffect,
  reply,
  type Transport,
  writeInput,
} from "../src/storage/call";
import { Keying } from "./keying";
import { DEPLOYMENT, NEARBY, type Runtime } from "./spoken";
import type { Book, Dialed, Members } from "../../../docs/spec/sync/peers.yaml";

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
  browse(add: Uint8Array, drop: Uint8Array): void;
  close(): void;
}

interface NativeCore {
  /** The addon's own store object, which an endpoint opens under the key of. */
  readonly store: unknown;
  call(mono: number, wall: number, request: Uint8Array, tail?: Uint8Array): Uint8Array;
  exchange(mono: number, wall: number, inputs: Uint8Array): Uint8Array;
  close(mono: number, wall: number): void;
}

interface Addon {
  openStore(
    path: string,
    entropy: Uint8Array,
    key: Uint8Array,
    mono: number,
    wall: number,
  ): NativeCore;
  openEndpoint(
    store: NativeCore,
    runtime: Runtime,
    relay: string | undefined,
    reports: (heard: Heard) => void,
  ): NativeEndpoint;
}

/** `holder`'s method `name`, called on `holder`; undefined when it has none. */
function method(holder: unknown, name: string): ((...args: unknown[]) => unknown) | undefined {
  if (holder === null || (typeof holder !== "object" && typeof holder !== "function"))
    return undefined;
  const found: unknown = Reflect.get(holder, name);
  if (typeof found !== "function") return undefined;
  return (...args) => {
    const result: unknown = Reflect.apply(found, holder, args);
    return result;
  };
}

function bytes(value: unknown, what: string): Uint8Array {
  if (value instanceof Uint8Array) return value;
  throw new Error(`nearby: the addon's ${what} answered no bytes`);
}

function decodeHeard(value: unknown): Heard | undefined {
  const heard = record(value);
  if (heard === undefined || typeof heard.kind !== "string") return undefined;
  const lent = (field: unknown): Uint8Array | undefined =>
    field instanceof Uint8Array ? field : undefined;
  return {
    kind: heard.kind,
    key: lent(heard.key),
    addresses: lent(heard.addresses),
    link: typeof heard.link === "number" ? heard.link : undefined,
    dialed: typeof heard.dialed === "boolean" ? heard.dialed : undefined,
    ended: typeof heard.ended === "string" ? heard.ended : undefined,
  };
}

function decodeCore(value: unknown): NativeCore | undefined {
  const call = method(value, "call");
  const exchange = method(value, "exchange");
  const close = method(value, "close");
  if (call === undefined || exchange === undefined || close === undefined) return undefined;
  return {
    store: value,
    call: (mono, wall, request, tail) => bytes(call(mono, wall, request, tail), "call"),
    exchange: (mono, wall, inputs) => bytes(exchange(mono, wall, inputs), "exchange"),
    close: (mono, wall) => void close(mono, wall),
  };
}

function decodeEndpoint(value: unknown): NativeEndpoint | undefined {
  const dial = method(value, "dial");
  const browse = method(value, "browse");
  const close = method(value, "close");
  const key: unknown = record(value)?.key;
  const port: unknown = record(value)?.port;
  if (dial === undefined || browse === undefined || close === undefined) return undefined;
  if (!(key instanceof Uint8Array) || typeof port !== "number") return undefined;
  return {
    key,
    port,
    dial: (peer, addresses, relay) => void dial(peer, addresses, relay),
    browse: (add, drop) => void browse(add, drop),
    close: () => void close(),
  };
}

/** The addon `value` loaded: its store and its endpoint, each answer decoded. */
function decodeAddon(value: unknown): Addon | undefined {
  const module = record(value);
  const store = method(module?.Store, "open");
  const endpoint = method(module?.Endpoint, "open");
  if (store === undefined || endpoint === undefined) return undefined;
  return {
    openStore: (path, entropy, key, mono, wall) => {
      const core = decodeCore(store(path, entropy, key, mono, wall));
      if (core === undefined) throw new Error("nearby: the addon opened no store");
      return core;
    },
    openEndpoint: (core, runtime, relay, reports) => {
      const opened = decodeEndpoint(
        endpoint(core.store, runtime.contract, runtime.schema, relay, (heard: unknown) => {
          const decoded = decodeHeard(heard);
          if (decoded !== undefined) reports(decoded);
        }),
      );
      if (opened === undefined) throw new Error("nearby: the addon opened no endpoint");
      return opened;
    },
  };
}

/** What the check asks a subject: a dial, or the end. */
type Order = { kind: "dial"; key: string; relayOnly: boolean } | { kind: "close" };

function decodeOrder(value: unknown): Order | undefined {
  const order = record(value);
  if (order === undefined) return undefined;
  if (order.kind === "close") return { kind: "close" };
  if (typeof order.key !== "string") return undefined;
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
 * advertises on the local network and browses it. The endpoint opening is the core's `endpoint`
 * input, and the wanted set the core derives from its book's members ({@link Members}) is its
 * `browse` effect, which goes to the endpoint; what DNS-SD reports goes to the core as `found`
 * and `browsed` ({@link Book}), and a key the book then holds addresses for is reported found; a
 * dial reads the core's book for the key alone ({@link Dialed}). It reports to the check over
 * the process's channel.
 */
class Subject {
  state: { kind: "open" } | { kind: "closed" } = { kind: "open" };
  private readonly book: CallBinding;
  private readonly endpoint: NativeEndpoint;

  private constructor(
    private readonly core: NativeCore,
    addon: Addon,
    relay: string,
  ) {
    this.book = new CallBinding(new Direct(core));
    this.endpoint = addon.openEndpoint(core, NEARBY, relay, (heard) => this.heard(heard));
    this.send({ kind: "key", key: Hex.encode(this.endpoint.key), port: this.endpoint.port });
    this.give({ kind: "endpoint", open: true, relay });
  }

  /** Opens the subject once the store holds its device key, read from or filled into `slot`. */
  static async open(
    core: NativeCore,
    addon: Addon,
    relay: string,
    slot: FileSlot,
  ): Promise<Subject> {
    await new Keying(slot, DEPLOYMENT).run((inputs) =>
      core.exchange(getTimerTime(), getWallTime(), inputs),
    );
    return new Subject(core, addon, relay);
  }

  private send(report: Record<string, unknown>): void {
    process.send?.(report);
  }

  /** Hands the core `input`, and the endpoint each `browse` its turn released. */
  private give(input: CoreInput): void {
    const answer = this.core.exchange(
      getTimerTime(),
      getWallTime(),
      Writer.encode((out) => writeInput(out, input)),
    );
    const browses = reply(answer, (read) => {
      read.bool();
      if (read.bool()) read.f64();
      const moves: Extract<CoreEffect, { kind: "browse" }>[] = [];
      while (!read.done) {
        const effect = readEffect(read);
        if (effect.kind === "browse") moves.push(effect);
      }
      return moves;
    });
    for (const move of browses) this.endpoint.browse(move.add, move.drop);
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
        void this.seek(heard.key);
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

  /** Reports `key` found once the book holds an address for it, which it does only when wanted. */
  private async seek(key: Uint8Array): Promise<void> {
    if (this.state.kind !== "open") return;
    const addresses = await this.book.book().read(key);
    if (addresses.length === 0) return;
    this.send({ kind: "found", key: Hex.encode(key), addresses: addresses.length / 18 });
  }

  async order(order: Order): Promise<void> {
    if (this.state.kind !== "open") return;
    switch (order.kind) {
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
  const addon = decodeAddon(createRequire(import.meta.url)(addonPath));
  if (addon === undefined) {
    process.exitCode = 2;
  } else {
    // The store key `bench-peer book lay` and `members` open this store under (`crates/bench-trace`, `KEY`).
    const key = new Uint8Array(32).fill(5);
    const core = addon.openStore(path, randomBytes(32), key, getTimerTime(), getWallTime());
    const subject = await Subject.open(core, addon, relay, new FileSlot(path));
    process.on("message", (message) => {
      const order = decodeOrder(message);
      if (order !== undefined) void subject.order(order);
    });
  }
}
