import { resolveObjectURL } from "node:buffer";
import { serialize } from "node:v8";
import { createRequire } from "node:module";
import { MessagePort, parentPort, workerData } from "node:worker_threads";

import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../../src/contract/wire";
import { decodeThreadData, NativeHost, type ThreadBundle } from "../../src/node/host";
import { WsDialer } from "../../src/node/socket";
import { Thread, type ThreadHost, type ThreadPort } from "../../src/node/thread";
import { FileSlot } from "../../src/node/slot";
import { NodeTransfer } from "../../src/node/transfer";
import { NativeStore } from "../../src/storage/native";
import { Artifact, type Dialed } from "../../src/storage/artifact";
import type { CoreAddon } from "../../src/storage/loop";
import type { NativeEndpoints } from "../../src/storage/peer";
import type { Dialer } from "../../src/storage/socket";
import type { WorkerRequest, WorkerResponse } from "../../src/worker/protocol";
import { record, text } from "../../src/lib/record";
import type { Inbound, Outbound, Transfer } from "../../src/storage/transfer";
import type { TransferSurface } from "../../src/storage/types";
import { Crossings as Calls } from "../ab/crossings";
import { Allocations } from "./allocations";
import { Holds } from "./holds";
import type { StoreSchema } from "../../src/storage/types";
import { Fault, Unlanded } from "./fault";
import { Outage } from "./outage";
import { Tamper, type Speaks } from "./tamper";
import type { Asked, Told, Denial } from "./threaded";

const require = createRequire(import.meta.url);

const MESSAGES = [
  "hello",
  "frame",
  "verdict",
  "lane",
  "note",
  "carried",
  "admitted",
  "take",
  "leave",
  "left",
  "holds",
  "undecided",
  "tips",
  "keys",
];

/** A key's first three bytes, which name a device in the link trace. */
function short(key: unknown): string {
  return key instanceof Uint8Array
    ? Array.from(key.subarray(0, 3), (b) => b.toString(16).padStart(2, "0")).join("")
    : "-";
}

/** The keys a `browse` names, each 32 bytes in turn, by their short names. */
function keys(bytes: Uint8Array): string {
  const names: string[] = [];
  for (let at = 0; at < bytes.length; at += 32) names.push(short(bytes.subarray(at, at + 32)));
  return names.join(",");
}

/** The link messages `bytes` holds whole, each named by its tag, for the link trace. */
function named(bytes: Uint8Array): string {
  const names: string[] = [];
  let at = 0;
  while (at < bytes.length) {
    let length = 0;
    let shift = 0;
    let byte = 0x80;
    while ((byte & 0x80) !== 0 && at < bytes.length) {
      byte = bytes[at++] ?? 0;
      length += (byte & 0x7f) * 2 ** shift;
      shift += 7;
    }
    const tag = bytes[at];
    const name = tag === undefined ? "?" : (MESSAGES[tag] ?? `#${tag}`);
    const body = bytes.subarray(at, at + length);
    names.push(
      length <= 24
        ? `${name}[${Array.from(body, (b) => b.toString(16).padStart(2, "0")).join("")}]`
        : name,
    );
    at += length;
  }
  return names.join(",");
}

/**
 * The uploading device's uplink, in bytes a millisecond (10 MiB/s): a POST to a backend on this
 * machine ends between two of the typist's deliveries, where one over a real uplink spans many.
 */
const UPLINK = (10 * 1024 * 1024) / 1000;

/** Epoch milliseconds, which the main thread's own clock reads alike. */
const now = (): number => performance.timeOrigin + performance.now();

/** What the bench hands its store thread: the store, its instruments, and its probe port. */
export interface DeviceWorkerData {
  readonly path: string;
  readonly bundle: ThreadBundle;
  readonly probe: MessagePort;
  readonly addon?: string;
  /** The frames the main thread taps, each handed to it as it crosses the socket. */
  readonly taps?: { readonly sent?: boolean; readonly received?: boolean };
  /** Whether the network starts down: every dial fails until the main thread raises it. */
  readonly down?: boolean;
  /** Whether the network starts held: every dial waits unsent until the main thread raises it. */
  readonly held?: boolean;
  /** Whether uploads ride a paced uplink, each answer held until the main thread answers it. */
  readonly posts?: boolean;
  /** Whether every download is withheld, each told to the main thread, until it says otherwise. */
  readonly withhold?: boolean;
  /** The side built against another wire contract from the first connection (`tamper.ts`). */
  readonly speaks?: Speaks;
  /** Whether each refusal of a reset reaches the device late (`Tamper.late`). */
  readonly late?: boolean;
  /** The marker whose records fail the push calls carrying them (`Tamper.poison`). */
  readonly poison?: string;
  /** Whether the calls `poison` fails are refused with a `ConvexError` (`Tamper.throws`). */
  readonly throws?: boolean;
  /** The URL upload reservations name instead (`Tamper.uploads`). */
  readonly uploads?: string;
  /** Counts the `watches` frames posted to the page, its waiters woken at each (`Threaded.posted`). */
  readonly watched?: SharedArrayBuffer;
}

/**
 * The thread's port to the main thread, counting while asked the messages that cross it each way
 * and their bytes as the structured clone serializes them.
 */
class Crossings implements ThreadPort {
  counting = false;
  readonly totals = { messages: 0, watches: 0, answers: 0 };
  messages = 0;
  bytes = 0;
  /** The `watches` frames posted to the page, each one transition, and the answers they carry. */
  watches = 0;
  answers = 0;

  constructor(
    private readonly port: ThreadPort,
    private readonly watched?: Int32Array,
    private readonly holds?: Holds,
  ) {}

  on(event: "message", listener: (request: WorkerRequest) => void): void {
    this.port.on(event, (request) => {
      this.holds?.request(request);
      this.count(request);
      this.totals.messages += 1;
      listener(request);
    });
  }

  /** A transition's posts reach the page as one `frames` message, each frame counted as its own. */
  postMessage(response: WorkerResponse): void {
    const frames = response.op === "frames" ? response.frames : [response];
    for (const frame of frames) this.holds?.response(frame);
    this.count(response);
    this.totals.messages += 1;
    let watches = 0;
    for (const frame of frames) {
      if (frame.op !== "watches") continue;
      watches += 1;
      this.totals.watches += 1;
      this.totals.answers += frame.answers.length;
      if (!this.counting) continue;
      this.watches += 1;
      this.answers += frame.answers.length;
    }
    this.port.postMessage(response);
    if (this.watched !== undefined && watches > 0) {
      Atomics.add(this.watched, 0, watches);
      Atomics.notify(this.watched, 0);
    }
  }

  close(): void {
    this.port.close();
  }

  private count(message: unknown): void {
    if (!this.counting) return;
    this.messages += 1;
    this.bytes += serialize(message).byteLength;
  }
}

/**
 * The bench's store thread: the product's `Thread` over the bench's application, which this build
 * carries as an application's own build would, its sockets and transfers instrumented as a check
 * asks, and a probe port of its own that answers what a check reads of the store and the thread
 * (`Asked`, `Told`). The product's protocol carries none of it.
 */
class DeviceHost implements ThreadHost {
  readonly path: string;
  readonly bundle: ThreadBundle;
  readonly performers: { dialer: Dialer; transfer: Transfer };
  private readonly artifact: Artifact;
  /** Every store call the addon answers, counted from before the store opens. */
  private readonly calls: Calls;
  private readonly fault: Fault;
  private readonly unlanding = new Unlanded();
  private readonly tamper = new Tamper();
  private store: NativeStore | undefined;
  private addon: CoreAddon | undefined;
  private readonly asked = new Map<number, () => void>();
  private next = 1;
  private tapped: boolean;
  /** Hands the live socket's device a frame as received, the tamper's `deploy` among them. */
  private deliver: ((text: string) => Promise<void>) | undefined;
  private readonly allocations = new Allocations();
  private readonly outage: Outage;
  private readonly withheld = new Withheld((told) => this.probe.postMessage(told));
  /** What the endpoint carried: messages and bytes each way, dials, links opened and ended. */
  private readonly peered = {
    sent: 0,
    sentBytes: 0,
    received: 0,
    receivedBytes: 0,
    dials: 0,
    opened: 0,
    ended: 0,
    found: 0,
    /** Each link event and order in turn, for a check that reports where its links stalled. */
    trace: [] as string[],
  };
  private readonly frames = {
    sent: 0,
    sentBytes: 0,
    received: 0,
    receivedBytes: 0,
    adds: 0,
    removes: 0,
    updates: 0,
    transitions: 0,
    mutations: 0,
    pushBytes: 0,
    pushRecords: 0,
    asked: 0,
    carried: 0,
  };

  constructor(
    private readonly data: DeviceWorkerData,
    private readonly probe: MessagePort,
    private readonly crossings: Crossings,
  ) {
    this.path = data.path;
    this.bundle = data.bundle;
    this.artifact =
      data.addon === undefined
        ? NativeHost.artifact()
        : Artifact.decode(require(data.addon), data.addon);
    this.calls = Calls.wrap(this.artifact.module);
    this.fault = Fault.wrap(this.artifact.module);
    this.tapped = data.taps !== undefined;
    this.tamper.speaks = data.speaks ?? null;
    this.tamper.late = data.late === true;
    this.tamper.poison = data.poison ?? null;
    this.tamper.throws = data.throws === true;
    this.tamper.uploads = data.uploads ?? null;
    this.outage = new Outage(this.tap(new WsDialer()), data.down === true, data.held === true);
    this.performers = {
      dialer: this.outage,
      transfer:
        data.posts === true
          ? new Posts(this)
          : data.withhold === true
            ? this.withheld
            : new NodeTransfer(),
    };
    probe.on("message", (asked: Asked) => void this.answer(asked));
    // The probe answers while the thread runs and never keeps it running past its close.
    probe.unref();
  }

  async schema(): Promise<StoreSchema> {
    const { benchApplication } = await import("./application");
    return await benchApplication().storeSchema();
  }

  dial(deployment: string, header?: string): Dialed | undefined {
    return this.artifact.dial(deployment, header);
  }

  async open(path: string): Promise<NativeStore> {
    const { Store } = this.artifact.module;
    const store = await NativeStore.open(
      {
        open: async (...args) => {
          const opened = await Store.open(...args);
          const addon =
            holds === undefined
              ? opened
              : new Proxy(opened, {
                  get: (target, key) => {
                    const value: unknown = Reflect.get(target, key);
                    if (typeof value !== "function") return value;
                    if (key !== "exchange") return value.bind(target);
                    return (...inputs: unknown[]) =>
                      holds.turn(() => Reflect.apply(value, target, inputs));
                  },
                });
          this.addon = addon;
          return addon;
        },
      },
      path,
      new FileSlot(path),
      "Bench",
      path,
      EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
      this.endpoints(),
    );
    this.store = store;
    return store;
  }

  async delete(path: string): Promise<void> {
    await this.artifact.module.Store.delete?.(path);
  }

  /** The addon's endpoint, each message and report it carries counted in `peered`. */
  private endpoints(): NativeEndpoints | undefined {
    const endpoints = this.artifact.module.Endpoint;
    if (endpoints === undefined) return undefined;
    const peered = this.peered;
    return {
      open: (store, contract, schema, relay, reports) => {
        const raw: unknown = Reflect.get(Object(store), Calls.raw) ?? store;
        const endpoint = endpoints.open(raw, contract, schema, relay, (heard) => {
          const kind = record(heard)?.kind;
          const bytes = record(heard)?.bytes;
          if (kind === "received" && bytes instanceof Uint8Array) {
            peered.received += 1;
            peered.receivedBytes += bytes.length;
          }
          const at = record(heard)?.link;
          const key = record(heard)?.key;
          const addresses = record(heard)?.addresses;
          if (kind === "found")
            peered.trace.push(
              `found ${short(key)} ${addresses instanceof Uint8Array ? addresses.length : 0}`,
            );
          else if (kind !== "browsed")
            peered.trace.push(
              `${String(kind)} ${String(at)}${kind === "received" && bytes instanceof Uint8Array ? ` ${bytes.length} ${named(bytes)}` : ""}${kind === "opened" ? ` dialed=${String(record(heard)?.dialed)} ${short(key)}` : ""}${kind === "ended" ? ` ${String(record(heard)?.ended)}` : ""}`,
            );
          if (kind === "opened") peered.opened += 1;
          if (kind === "ended") peered.ended += 1;
          if (kind === "found") peered.found += 1;
          reports(heard);
        });
        return {
          dial: (key, addresses, relayed) => {
            peered.dials += 1;
            peered.trace.push(`dial ${short(key)} ${addresses.length} relayed=${String(relayed)}`);
            endpoint.dial(key, addresses, relayed);
          },
          send: (link, channel, bytes) => {
            peered.sent += 1;
            peered.sentBytes += bytes.length;
            peered.trace.push(`send ${link} ${bytes.length} ${named(bytes)}`);
            endpoint.send(link, channel, bytes);
          },
          channel: (link) => endpoint.channel(link),
          closeLink: (link) => {
            peered.trace.push(`close ${link}`);
            endpoint.closeLink(link);
          },
          refuse: (link, reason) => endpoint.refuse(link, reason),
          browse: (add, drop) => {
            peered.trace.push(`browse +${keys(add)} -${keys(drop)}`);
            endpoint.browse(add, drop);
          },
          close: () => endpoint.close(),
        };
      },
    };
  }

  /** Tells the main thread `told` and waits for its answer. */
  ask(told: (id: number) => Told): Promise<void> {
    const id = this.next++;
    return new Promise((resolve) => {
      this.asked.set(id, resolve);
      this.probe.postMessage(told(id));
    });
  }

  /** The row `id` of `table` as the store holds it, read through its `by_id` index. */
  private async row(table: string, id: string): Promise<Record<string, unknown> | undefined> {
    const { docs } = await this.opened.doc.page.read({
      table,
      index: "by_id",
      bounds: [{ kind: "eq", value: id }],
      order: "asc",
      pageSize: 1,
    });
    return docs[0];
  }

  private async answer(asked: Asked): Promise<void> {
    switch (asked.op) {
      case "answer":
        this.asked.get(asked.id)?.();
        this.asked.delete(asked.id);
        return;
      case "untap":
        this.tapped = false;
        return;
      case "fault":
        this.fault.arm();
        return this.reply(asked.id, null);
      case "unland":
        this.unlanding.arm(asked.count);
        return this.reply(asked.id, this.unlanding.thrown);
      case "tamper":
        this.tamper.breaks = asked.breaks;
        return this.reply(asked.id, this.tamper.tampered);
      case "tampered":
        await this.tamper.reaches(asked.count);
        return this.reply(asked.id, this.tamper.tampered);
      case "speaks":
        this.tamper.speaks = asked.speaks;
        return this.reply(asked.id, this.tamper.tampered);
      case "rerun":
        return this.reply(asked.id, this.tamper.rerun());
      case "deploy": {
        const deployed = this.tamper.deploy(asked.answer, asked.reruns);
        if (deployed !== undefined) await this.deliver?.(deployed);
        return this.reply(asked.id, this.tamper.tampered);
      }
      case "online":
        await this.opened.remote.network(asked.online);
        return this.reply(asked.id, null);
      case "withhold":
        this.withheld.downloads = asked.downloads;
        this.withheld.garbles = asked.garbles;
        return this.reply(asked.id, null);
      case "network":
        if (asked.cut === true) this.outage.cut();
        else if (asked.down) this.outage.down = true;
        else this.outage.raise();
        return;
      case "close":
        this.outage.close(asked.code, asked.reason);
        return;
      case "holds":
        return this.reply(asked.id, (await this.row(asked.table, asked.row)) !== undefined);
      case "read":
        return this.reply(asked.id, (await this.row(asked.table, asked.row)) ?? null);
      case "allocations":
        return this.reply(asked.id, this.allocations.read());
      case "calls":
        return this.reply(asked.id, this.calls.read());
      case "frames":
        return this.reply(asked.id, { ...this.frames, ...this.crossings.totals });
      case "peered":
        return this.reply(asked.id, { ...this.peered, trace: [...this.peered.trace] });
      case "meter":
        return this.reply(asked.id, {
          store: this.allocations.read(),
          calls: this.calls.read(),
          reads: { ...(await this.opened.doc.counts()) },
          frames: { ...this.frames },
          heap: this.heap(),
          crossings: { ...this.crossings.totals },
        });
      case "stall": {
        const stall: unknown = Reflect.get(Object(this.addon), "stall");
        return this.reply(
          asked.id,
          typeof stall === "function" ? Reflect.apply(stall, this.addon, []) : null,
        );
      }
      case "resolve": {
        const blob = resolveObjectURL(asked.url);
        return this.reply(
          asked.id,
          blob === undefined ? null : { type: blob.type, bytes: await blob.arrayBuffer() },
        );
      }
      case "reads":
        return this.reply(asked.id, { ...(await this.opened.doc.counts()) });
      case "builtins":
        return this.reply(asked.id, Reflect.get(process, "moduleLoadList"));
      case "loaded":
        return this.reply(asked.id, this.data.addon ?? process.env.CONVEX_EMBEDDED_NATIVE);
      case "count": {
        const { crossings } = this;
        const { bytes, messages, watches, answers } = crossings;
        this.reply(asked.id, { bytes, messages, watches, answers });
        crossings.counting = asked.on;
        crossings.messages = 0;
        crossings.bytes = 0;
        crossings.watches = 0;
        crossings.answers = 0;
        return;
      }
    }
  }

  private get opened(): NativeStore {
    if (this.store === undefined) throw new Error("the bench thread has no store open");
    return this.store;
  }

  private reply(id: number, value: unknown): void {
    this.probe.postMessage({ id, op: "answer", value } satisfies Told);
  }

  /**
   * `dialer`'s sockets, each frame handed to the main thread while a check taps them, and each
   * received frame through the tamper.
   */
  private heap(): number[] {
    const read: unknown = Reflect.get(Object(this.artifact.module), "heapRead");
    const counts: unknown = typeof read === "function" ? Reflect.apply(read, undefined, []) : [];
    return Array.isArray(counts) ? counts.map(Number) : [];
  }

  private counted(direction: "sent" | "received", text: string): void {
    const { frames } = this;
    const among = (word: string): number => {
      let count = 0;
      for (let at = text.indexOf(word); at !== -1; at = text.indexOf(word, at + word.length))
        count += 1;
      return count;
    };
    if (direction === "sent") {
      frames.sent += 1;
      frames.sentBytes += Buffer.byteLength(text);
      frames.adds += among('"type":"Add"');
      frames.removes += among('"type":"Remove"');
      const mutations = among('"type":"Mutation"');
      frames.mutations += mutations;
      if (mutations > 0) {
        frames.pushBytes += Buffer.byteLength(text);
        frames.pushRecords += among('"randomSeed"');
        frames.asked += among('"seed":"');
      }
      frames.carried += among('"carried":true');
    } else {
      frames.received += 1;
      frames.receivedBytes += Buffer.byteLength(text);
      frames.updates += among('"type":"QueryUpdated"');
      frames.transitions += among('"type":"Transition"');
    }
  }

  private tap(dialer: Dialer): Dialer {
    const { taps } = this.data;
    const told = (direction: "sent" | "received", text: string) => {
      this.counted(direction, text);
      if (this.tapped && taps?.[direction] === true)
        this.probe.postMessage({ direction, op: "frame", text } satisfies Told);
    };
    return {
      dial: (socket, url, headers, events) => {
        const withheld: string[] = [];
        const deliver = async (text: string): Promise<void> => {
          told("received", text);
          await events.message(text);
          this.tamper.delivered(text);
        };
        this.deliver = deliver;
        const line = dialer.dial(socket, url, headers, {
          open: () => events.open(),
          gone: (reason, code) => events.gone(reason, code),
          message: async (received) => {
            if (this.tamper.lost(received)) {
              events.gone("the push's answer was lost");
              line.close(1000, "the push's answer was lost");
              return;
            }
            for (const text of this.tamper.order(this.tamper.frame(received), withheld))
              await deliver(text);
          },
        });
        return {
          send: (message) => {
            const text = this.tamper.sent(message);
            if (text === undefined) return;
            told("sent", text);
            line.send(text);
          },
          close: (code, reason) => line.close(code, reason),
        };
      },
    };
  }
}

/**
 * Node's transfer over an uplink of `UPLINK`, each chunk sent no sooner than the uplink carries
 * the ones before it, telling the main thread each upload's size and when its POST began and
 * answered, and handing the device its answer only once the main thread answered that.
 */
class Posts implements Transfer {
  private readonly inner = new NodeTransfer();

  constructor(private readonly host: DeviceHost) {}

  async upload(
    store: TransferSurface,
    upload: Outbound,
  ): Promise<{ status: number; body: string }> {
    const from = now();
    let sent = 0;
    const paced: TransferSurface = {
      chunk: async (op, index) => {
        const piece = await store.chunk(op, index);
        sent += piece?.length ?? 0;
        await new Promise((resolve) => setTimeout(resolve, from + sent / UPLINK - now()));
        return piece;
      },
      append: (op, piece) => store.append(op, piece),
    };
    const answer = await this.inner.upload(paced, upload);
    await this.host.ask((id) => ({ id, op: "posted", post: [from, now()], size: upload.size }));
    return answer;
  }

  download(store: TransferSurface, download: Inbound, signal: AbortSignal) {
    return this.inner.download(store, download, signal);
  }
}

/**
 * Node's transfer that withholds each download as `downloads` says, told to the main thread by its
 * URL: `unavailable` fails it unread as a server answering 503 fails it, `missing` as a deleted
 * file's 404, and `garbled` reads it whole with its first byte flipped, so the device holds a row
 * naming a file whose bytes it lacks for as long as a check needs; `refused` fails it, and every
 * upload with it, unanswered, as a host refusing the connection does. With `garbles`, each upload's
 * first byte is flipped as it is sent, so the file the deployment stores is not the one reserved;
 * each POST is told to the main thread.
 */
class Withheld implements Transfer {
  private readonly inner = new NodeTransfer();
  downloads: Denial = "unavailable";
  garbles = false;

  constructor(private readonly told: (told: Told) => void) {}

  upload(store: TransferSurface, upload: Outbound): Promise<{ status: number; body: string }> {
    this.told({ op: "sent", garbled: this.garbles });
    if (this.downloads === "refused") return Promise.reject(Withheld.#refused());
    if (!this.garbles) return this.inner.upload(store, upload);
    const garbled: TransferSurface = {
      chunk: async (op, index) => {
        const piece = await store.chunk(op, index);
        return index === 0 && piece !== undefined ? Withheld.#flipped(piece) : piece;
      },
      append: (op, piece) => store.append(op, piece),
    };
    return this.inner.upload(garbled, upload);
  }

  async download(store: TransferSurface, download: Inbound, signal: AbortSignal) {
    if (this.downloads === "read") return await this.inner.download(store, download, signal);
    this.told({ op: "withheld", url: download.url });
    if (this.downloads === "refused") throw Withheld.#refused();
    if (this.downloads === "unavailable") return 503;
    if (this.downloads === "missing") return 404;
    let first = true;
    const garbled: TransferSurface = {
      chunk: (op, index) => store.chunk(op, index),
      append: (op, piece) => {
        const appended = first ? Withheld.#flipped(piece) : piece;
        first = false;
        return store.append(op, appended);
      },
    };
    return await this.inner.download(garbled, download, signal);
  }

  static #refused(this: void): TypeError {
    return new TypeError("fetch failed: connect ECONNREFUSED");
  }

  static #flipped(this: void, piece: Uint8Array): Uint8Array {
    const flipped = piece.slice();
    flipped[0] = (flipped[0] ?? 0) ^ 0xff;
    return flipped;
  }
}

/** What the bench's main thread handed this thread, or `undefined` for anything else. */
function decodeData(input: unknown): DeviceWorkerData | undefined {
  const fields = record(input);
  const path = text(fields?.path);
  const probe = fields?.probe;
  const bundle = decodeThreadData({ application: "", path, bundle: fields?.bundle })?.bundle;
  if (path === undefined || bundle === undefined || !(probe instanceof MessagePort))
    return undefined;
  const addon = text(fields?.addon);
  if (fields?.addon !== undefined && addon === undefined) return undefined;
  const taps = record(fields?.taps);
  const poison = text(fields?.poison);
  const uploads = text(fields?.uploads);
  return {
    path,
    bundle,
    probe,
    ...(addon === undefined ? {} : { addon }),
    ...(taps === undefined
      ? {}
      : { taps: { sent: taps.sent === true, received: taps.received === true } }),
    ...(fields?.down === true ? { down: true } : {}),
    ...(fields?.held === true ? { held: true } : {}),
    ...(fields?.posts === true ? { posts: true } : {}),
    ...(fields?.withhold === true ? { withhold: true } : {}),
    ...(fields?.late === true ? { late: true } : {}),
    ...(poison === undefined ? {} : { poison }),
    ...(fields?.throws === true ? { throws: true } : {}),
    ...(uploads === undefined ? {} : { uploads }),
    ...(fields?.watched instanceof SharedArrayBuffer ? { watched: fields.watched } : {}),
    ...(fields?.speaks === "device" ||
    fields?.speaks === "deployment" ||
    fields?.speaks === "older" ||
    fields?.speaks === "rotated" ||
    fields?.speaks === "unstamped"
      ? { speaks: fields.speaks }
      : {}),
  };
}

const data = decodeData(workerData);
if (parentPort === null || data === undefined)
  throw new Error("the bench thread was started outside the bench's device");
const holds =
  process.env.EMBEDDED_HOLDS === undefined ? undefined : new Holds(process.env.EMBEDDED_HOLDS);
const crossings = new Crossings(
  parentPort,
  data.watched === undefined ? undefined : new Int32Array(data.watched),
  holds,
);
new Thread(crossings, new DeviceHost(data, data.probe, crossings));
