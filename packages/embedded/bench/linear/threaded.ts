import { MessageChannel, type MessagePort } from "node:worker_threads";
import { pathToFileURL } from "node:url";

import { EmbeddedClient } from "../../src/client/client";
import { ThreadRunner, type ThreadStart } from "../../src/node/runner";
import type { Counts } from "../ab/pairs";
import { benchApplication } from "./application";
import type { ThreadBundle } from "../../src/node/host";
import type { DeviceWorkerData } from "./device-worker";
import type { Breaks, Rerun, Speaks } from "./tamper";
import type { Recorded } from "../recorded";

/** What the main thread asks the bench's store thread over its probe port. */
export type Asked =
  | { readonly op: "answer"; readonly id: number }
  | { readonly op: "untap" }
  /** Arms the bench's fault: every store turn from the next on throws (`fault.ts`). */
  | { readonly op: "fault"; readonly id: number }
  | { readonly op: "unland"; readonly id: number; readonly count: number }
  /** Arms or disarms the frames' tamper (`tamper.ts`), answered with the frames it altered. */
  | { readonly op: "tamper"; readonly id: number; readonly breaks: Breaks | null }
  | { readonly op: "tampered"; readonly id: number; readonly count: number }
  /** Builds a side against another wire contract, or neither on `null` (`tamper.ts`). */
  | { readonly op: "speaks"; readonly id: number; readonly speaks: Speaks | null }
  /** Asks the queries a deploy runs again for the device (`Tamper.rerun`). */
  | { readonly op: "rerun"; readonly id: number }
  /** A deploy answering `answer` and `reruns` (`Tamper.deploy`). */
  | {
      readonly op: "deploy";
      readonly id: number;
      readonly answer: unknown;
      readonly reruns: { queryId: number; value: unknown }[];
    }
  /** Hands the core the network's change, as a browser's `online` and `offline` events do. */
  | { readonly op: "online"; readonly id: number; readonly online: boolean }
  /** Withholds every download as `downloads` says, and garbles each upload while `garbles`. */
  | {
      readonly op: "withhold";
      readonly id: number;
      readonly downloads: Withholding;
      readonly garbles: boolean;
    }
  | { readonly op: "network"; readonly down: boolean; readonly cut?: boolean }
  | { readonly op: "close"; readonly code: number; readonly reason: string }
  | {
      readonly op: "holds" | "read";
      readonly id: number;
      readonly table: string;
      readonly row: string;
    }
  | { readonly op: "allocations"; readonly id: number }
  | { readonly op: "calls"; readonly id: number }
  | { readonly op: "meter"; readonly id: number }
  | { readonly op: "stall"; readonly id: number }
  /** The type and bytes of an object URL the device minted, which only its own thread resolves. */
  | { readonly op: "resolve"; readonly id: number; readonly url: string }
  | { readonly op: "frames"; readonly id: number }
  /** What the device's endpoint carried (`device-worker.ts`). */
  | { readonly op: "peered"; readonly id: number }
  | { readonly op: "reads"; readonly id: number }
  | { readonly op: "builtins"; readonly id: number }
  | { readonly op: "loaded"; readonly id: number }
  /** Answers the crossings counted since the last `count`, and counts from now while `on`. */
  | { readonly op: "count"; readonly id: number; readonly on: boolean };

/** What the bench's store thread tells the main thread over its probe port. */
export type Told =
  | { readonly op: "answer"; readonly id: number; readonly value: unknown }
  | { readonly op: "frame"; readonly direction: "sent" | "received"; readonly text: string }
  | {
      readonly op: "posted";
      readonly id: number;
      readonly size: number;
      readonly post: [number, number];
    }
  | { readonly op: "withheld"; readonly url: string }
  | { readonly op: "sent"; readonly garbled: boolean };

/**
 * How a withholding device answers its downloads: `read` reads them, `unavailable` fails them as a
 * 503, `missing` as a deleted file's 404, `garbled` reads them whole with their first byte flipped,
 * `refused` fails them and every upload unanswered, as a host refusing the connection does.
 */
export type Withholding = "read" | "unavailable" | "missing" | "garbled" | "refused";

/** How a check instruments its device's socket and uploads, which run on the store's thread. */
export interface Instruments {
  readonly taps?: {
    readonly sent?: (text: string) => void;
    readonly received?: (text: string) => void;
  };
  /** Whether the network starts down. */
  readonly down?: boolean;
  /**
   * Whether the network starts held: every dial waits unsent until `network.raise`, so the core's
   * turns before it are the store's own.
   */
  readonly held?: boolean;
  /** The side built against another wire contract from the first connection. */
  readonly speaks?: Speaks;
  /** Whether each refusal of a reset reaches the device late (`Tamper.late`). */
  readonly late?: boolean;
  /** The marker whose records fail the push calls carrying them (`Tamper.poison`). */
  readonly poison?: string;
  /** Whether the calls `poison` fails are refused with a `ConvexError` (`Tamper.throws`). */
  readonly throws?: boolean;
  /** The URL upload reservations name instead (`Tamper.uploads`). */
  readonly uploads?: string;
  /** Each upload over a paced uplink: its size and POST, answered to the device after `answered`. */
  readonly posts?: {
    readonly posted: (size: number, post: [number, number]) => void;
    readonly answered: (size: number) => Promise<void>;
  };
  /** Each download withheld, by its URL, while the device withholds them, as it does from its start. */
  readonly withheld?: (url: string) => void;
  /** Each upload the withholding device sent, and whether it garbled it. */
  readonly sent?: (garbled: boolean) => void;
  /** Counts the `watches` frames the store thread posts, which `Threaded.posted` waits on. */
  readonly watched?: SharedArrayBuffer;
  /** Hears every span the client publishes and every call of its OpenTelemetry mirror. */
  readonly recorded?: Recorded;
}

/** What crossed between the threads while counting (`Threaded.count`). */
export interface Crossed {
  readonly messages: number;
  readonly bytes: number;
  readonly watches: number;
  readonly answers: number;
}

interface Build {
  readonly entry: URL;
  readonly addon: string;
}

/**
 * A bench device as the product runs one on Node and Bun: the client on this thread, its store,
 * runtime and replication on the store's thread (`device-worker.ts`, built beside the bench's
 * entries), reached for what a check reads of the store through the thread's probe port.
 */
export class Threaded {
  readonly client: EmbeddedClient;
  private probe: MessagePort | undefined;
  private readonly waiting = new Map<number, (value: unknown) => void>();
  private next = 1;
  private down: boolean;
  private held: boolean;

  constructor(
    path: string,
    url: string | undefined,
    private readonly instruments: Instruments = {},
    private readonly build?: Build,
  ) {
    this.down = instruments.down === true;
    this.held = instruments.held === true;
    const remote = url === undefined ? undefined : { url };
    const entry = process.argv[1];
    if (entry === undefined) throw new Error("the bench runs from an entry file");
    this.client = new EmbeddedClient({
      hosted: remote,
      ...(instruments.recorded === undefined ? {} : { otel: instruments.recorded.otel }),
      runner: new ThreadRunner({
        application: () => Promise.resolve(benchApplication()),
        entry: build?.entry ?? new URL("device-worker.mjs", pathToFileURL(entry)),
        path,
        remote,
        start: ({ bundle }) => this.start(path, bundle),
      }),
    });
  }

  /** Whether the store holds the row, read at once from its current state. */
  holds(table: string, row: string): Promise<boolean> {
    return this.ask((id) => ({ id, op: "holds", row, table })).then((held) => held === true);
  }

  /** The row's document as the store holds it, or `null`. */
  read(table: string, row: string): Promise<unknown> {
    return this.ask((id) => ({ id, op: "read", row, table }));
  }

  /** What the store thread's JavaScript heap has allocated since it started, in bytes. */
  allocations(): Promise<number> {
    return this.ask((id) => ({ id, op: "allocations" })).then((bytes) =>
      typeof bytes === "number" ? bytes : 0,
    );
  }

  meter(): Promise<unknown> {
    return this.ask((id) => ({ id, op: "meter" }));
  }

  frames(): Promise<unknown> {
    return this.ask((id) => ({ id, op: "frames" }));
  }

  peered(): Promise<unknown> {
    return this.ask((id) => ({ id, op: "peered" }));
  }

  /** The type and bytes of the object URL `url` the device minted, or `undefined` for none. */
  async resolve(url: string): Promise<{ type: string; bytes: ArrayBuffer } | undefined> {
    const said = await this.ask((id) => ({ id, op: "resolve", url }));
    const type: unknown = Reflect.get(Object(said), "type");
    const bytes: unknown = Reflect.get(Object(said), "bytes");
    return typeof type === "string" && bytes instanceof ArrayBuffer ? { type, bytes } : undefined;
  }

  stall(): Promise<string | undefined> {
    return this.ask((id) => ({ id, op: "stall" })).then((said) =>
      typeof said === "string" ? said : undefined,
    );
  }

  /** What the store thread's core has counted of its reads, as running totals. */
  reads(): Promise<Record<string, number>> {
    return this.ask((id) => ({ id, op: "reads" })).then((counted) => {
      const fields = typeof counted === "object" && counted !== null ? counted : {};
      return Object.fromEntries(
        Object.entries(fields).flatMap(([name, value]) =>
          typeof value === "number" ? [[name, value]] : [],
        ),
      );
    });
  }

  builtins(): Promise<string[]> {
    return this.ask((id) => ({ id, op: "builtins" })).then((loaded) =>
      Array.isArray(loaded) ? loaded.filter((name) => typeof name === "string") : [],
    );
  }

  /** The addon path the store thread loaded. */
  loaded(): Promise<string | undefined> {
    return this.ask((id) => ({ id, op: "loaded" })).then((addon) =>
      typeof addon === "string" ? addon : undefined,
    );
  }

  /** The store calls the store thread's addon answered, as running totals. */
  calls(): Promise<Counts> {
    return this.ask((id) => ({ id, op: "calls" })).then((counted) => {
      const fields = typeof counted === "object" && counted !== null ? counted : {};
      const total = (name: string): number => {
        const value: unknown = Reflect.get(fields, name);
        return typeof value === "number" ? value : 0;
      };
      const native: unknown = Reflect.get(fields, "native");
      return {
        calls: total("calls"),
        exchanges: total("exchanges"),
        waits: total("waits"),
        bytes: total("bytes"),
        ...(typeof native === "number" ? { native } : {}),
      };
    });
  }

  /**
   * The messages that crossed between the threads, and their serialized bytes, since the last
   * call, with the `watches` messages among them and the answers those carry; counting goes on
   * from now while `on`.
   */
  count(on: boolean): Promise<Crossed> {
    return this.ask((id) => ({ id, on, op: "count" })).then((counted) => {
      const fields = typeof counted === "object" && counted !== null ? counted : {};
      const total = (name: string): number => {
        const value: unknown = Reflect.get(fields, name);
        return typeof value === "number" ? value : 0;
      };
      return {
        messages: total("messages"),
        bytes: total("bytes"),
        watches: total("watches"),
        answers: total("answers"),
      };
    });
  }

  /** Arms the store thread's fault, answered once armed: every turn from the next on throws. */
  async fault(): Promise<void> {
    await this.ask((id) => ({ id, op: "fault" }));
  }

  /** Fails the landing of the next `count` publications' edits; answers the landings failed so far. */
  async unland(count: number): Promise<number> {
    const thrown = await this.ask((id) => ({ count, id, op: "unland" }));
    return typeof thrown === "number" ? thrown : 0;
  }

  /** Arms the received frames' tamper with what it breaks, or disarms it on `null`; answers the frames it altered so far. */
  async tamper(breaks: Breaks | null): Promise<number> {
    const tampered = await this.ask((id) => ({ breaks, id, op: "tamper" }));
    return typeof tampered === "number" ? tampered : 0;
  }

  async tampered(count: number): Promise<void> {
    await this.ask((id) => ({ count, id, op: "tampered" }));
  }

  /** Builds `speaks` against another wire contract, or neither on `null`. */
  async speaks(speaks: Speaks | null): Promise<void> {
    await this.ask((id) => ({ id, op: "speaks", speaks }));
  }

  /** A deploy answering `answer`, with `run` answering each query the device added under another contract. */
  async deploy(
    answer: unknown,
    run: (udfPath: string, args: unknown) => Promise<unknown>,
  ): Promise<void> {
    const held = await this.ask((id) => ({ id, op: "rerun" }));
    const reruns = await Promise.all(
      (Array.isArray(held) ? (held as Rerun[]) : []).map(async ({ queryId, udfPath, args }) => ({
        queryId,
        value: await run(udfPath, args),
      })),
    );
    await this.ask((id) => ({ answer, id, op: "deploy", reruns }));
  }

  /** Hands the core the network's change, answered once the core took it. */
  async online(online: boolean): Promise<void> {
    await this.ask((id) => ({ id, online, op: "online" }));
  }

  /** Withholds every download from now as `downloads` says, garbling uploads while `garbles`; answered once taken. */
  async withhold(downloads: Withholding, garbles = false): Promise<void> {
    await this.ask((id) => ({ id, downloads, garbles, op: "withhold" }));
  }

  /** Stops handing the main thread the socket's frames. */
  untap(): void {
    this.probe?.postMessage({ op: "untap" } satisfies Asked);
  }

  /** The device's network: down fails every dial; `cut` takes it down and ends every socket; `raise` brings it up and sends the dials a hold kept. */
  readonly network = {
    cut: (): void => {
      this.down = true;
      this.probe?.postMessage({ cut: true, down: true, op: "network" } satisfies Asked);
    },
    raise: (): void => {
      this.down = false;
      this.held = false;
      this.probe?.postMessage({ down: false, op: "network" } satisfies Asked);
    },
    close: (code: number, reason: string): void => {
      this.probe?.postMessage({ code, op: "close", reason } satisfies Asked);
    },
  };

  async close(): Promise<void> {
    try {
      await this.client.close();
    } finally {
      this.release();
    }
  }

  private release(): void {
    this.probe?.close();
    this.probe = undefined;
    for (const answer of this.waiting.values()) answer(undefined);
    this.waiting.clear();
  }

  private start(path: string, bundle: ThreadBundle): ThreadStart {
    this.release();
    const { port1, port2 } = new MessageChannel();
    this.probe = port1;
    port1.on("message", (told: Told) => void this.told(port1, told));
    const { taps, posts, speaks, late, poison, throws, uploads, withheld, sent, watched } =
      this.instruments;
    const data: DeviceWorkerData = {
      path,
      bundle,
      probe: port2,
      ...(this.build === undefined ? {} : { addon: this.build.addon }),
      ...(taps === undefined
        ? {}
        : { taps: { sent: taps.sent !== undefined, received: taps.received !== undefined } }),
      ...(this.down ? { down: true } : {}),
      ...(this.held ? { held: true } : {}),
      ...(posts === undefined ? {} : { posts: true }),
      ...(withheld === undefined && sent === undefined ? {} : { withhold: true }),
      ...(speaks === undefined ? {} : { speaks }),
      ...(late === true ? { late } : {}),
      ...(poison === undefined ? {} : { poison }),
      ...(throws === true ? { throws } : {}),
      ...(uploads === undefined ? {} : { uploads }),
      ...(watched === undefined ? {} : { watched }),
    };
    return { data, transfer: [port2] };
  }

  private async told(port: MessagePort, told: Told): Promise<void> {
    switch (told.op) {
      case "answer":
        this.waiting.get(told.id)?.(told.value);
        this.waiting.delete(told.id);
        return;
      case "frame":
        if (told.direction === "sent") this.instruments.taps?.sent?.(told.text);
        else this.instruments.taps?.received?.(told.text);
        return;
      case "sent":
        this.instruments.sent?.(told.garbled);
        return;
      case "withheld":
        this.instruments.withheld?.(told.url);
        return;
      case "posted": {
        const { posts } = this.instruments;
        posts?.posted(told.size, told.post);
        await posts?.answered(told.size);
        port.postMessage({ id: told.id, op: "answer" } satisfies Asked);
        return;
      }
    }
  }

  private ask(asked: (id: number) => Asked): Promise<unknown> {
    const probe = this.probe;
    if (probe === undefined) return Promise.reject(new Error("the device is not open"));
    const id = this.next++;
    return new Promise((resolve) => {
      this.waiting.set(id, resolve);
      probe.postMessage(asked(id));
    });
  }
}
