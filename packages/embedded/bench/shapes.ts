import { mkdirSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexClient, ConvexHttpClient } from "convex/browser";
import { type FunctionReference, makeFunctionReference } from "convex/server";
import type { Value } from "convex/values";

import { record } from "../src/lib/record";
import { Allocations } from "./linear/allocations";
import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import { Wire } from "./linear/wire";
import { Marks } from "./marks";
import type { Setting } from "./search";
import { BrowserReplica } from "./tabs/replica";

const query = (name: string) => makeFunctionReference<"query">(name);
const mutation = (name: string) => makeFunctionReference<"mutation">(name);

const PAGE = 64;
const BODY = 40;
const SEED = 500;
const QUERY_ROWS = 8;
const FIELD_ROWS = 4;
const USAGE = {
  "docs.read": "databaseReadDocuments",
  "docs.read.bytes": "databaseReadBytes",
  "docs.written": "databaseWriteDocuments",
  "docs.written.bytes": "databaseWriteBytes",
} as const;

const CONTINUING = new Set(["rust.bytes", "rust.blocks", "client.js", "callbacks"]);

type Totals = Record<string, number>;

const API = {
  embedded: {
    paged: query("watch:paged"),
    window: query("watch:window"),
    bump: mutation("watch:bump"),
    seed: mutation("watch:seed"),
    fieldsPage: query("shapes:page"),
    fieldsSet: mutation("shapes:set"),
    fieldsSeed: mutation("shapes:seed"),
  },
  plain: {
    paged: query("controls:rows"),
    window: query("controls:window"),
    bump: mutation("controls:bump"),
    seed: mutation("controls:seed"),
    fieldsPage: query("controls:shapePage"),
    fieldsSet: mutation("controls:shapeSet"),
    fieldsSeed: mutation("controls:shapeSeed"),
  },
} as const;

const LOCAL = {
  insert: mutation("local/shapes:insert"),
  overwrite: mutation("local/shapes:overwrite"),
  remove: mutation("local/shapes:remove"),
  point: query("local/shapes:point"),
  page: query("local/shapes:page"),
};

type Name = keyof typeof API;
type Api = (typeof API)[Name];

interface Lane {
  readonly name: Name;
  readonly api: Api;
  watch(
    reference: FunctionReference<"query">,
    args: Record<string, Value>,
    answered: (answer: unknown) => void,
    failed: (error: unknown) => void,
  ): () => void;
  mutation(reference: FunctionReference<"mutation">, args: Record<string, Value>): Promise<unknown>;
  reconnect(): Promise<void>;
  reopen(): Promise<void>;
  close(): Promise<void>;
  totals(): Promise<Totals>;
  moving(): Promise<number>;
  settled(): Promise<void>;
  readonly bytes: number;
}

const directory = (path: string): number => {
  let total = 0;
  try {
    for (const entry of readdirSync(path, { withFileTypes: true, recursive: true }))
      if (entry.isFile()) total += statSync(join(entry.parentPath, entry.name)).size;
  } catch {
    return 0;
  }
  return total;
};

class EmbeddedLane implements Lane {
  readonly name = "embedded";
  readonly api = API.embedded;
  readonly device: Replica;
  settling = true;

  constructor(
    readonly path: string,
    url: string,
    private readonly online = true,
    down = false,
  ) {
    this.device = new Replica(path, url, down ? { down: true } : {});
  }

  open(): Promise<void> {
    return this.device.open(this.online);
  }

  watch(
    reference: FunctionReference<"query">,
    args: Record<string, Value>,
    answered: (answer: unknown) => void,
    failed: (error: unknown) => void,
  ): () => void {
    return this.device.watch(reference, args, answered, failed);
  }

  mutation(
    reference: FunctionReference<"mutation">,
    args: Record<string, Value>,
  ): Promise<unknown> {
    return this.device.mutation(reference, args);
  }

  async reconnect(): Promise<void> {
    this.device.network.cut();
    await this.device.replication((state) => state.status !== "online");
    this.device.network.raise();
    await this.device.idle();
  }

  async reopen(): Promise<void> {
    await this.device.close();
    await this.device.open(this.online);
  }

  close(): Promise<void> {
    return this.device.destroy();
  }

  async totals(): Promise<Totals> {
    const read = record(await this.device.meter()) ?? {};
    const heap = Array.isArray(read.heap) ? read.heap : [];
    const calls = record(read.calls) ?? {};
    const reads = record(read.reads) ?? {};
    const frames = record(read.frames) ?? {};
    const crossings = record(read.crossings) ?? {};
    return {
      "store.js": Number(read.store ?? 0),
      "rust.bytes": Number(heap[0] ?? 0),
      "rust.blocks": Number(heap[1] ?? 0),
      calls: Number(calls.calls ?? 0) + Number(calls.exchanges ?? 0),
      "store.bytes": Number(calls.bytes ?? 0),
      reads: Number(reads.reads ?? 0),
      pages: Number(reads.pages ?? 0),
      decoded: Number(reads.decoded ?? 0),
      "lsm.ops": Number(reads.operations ?? 0),
      "lsm.steps": Number(reads.steps ?? 0),
      "lsm.misses": Number(reads.misses ?? 0),
      rereads: Number(reads.rereads ?? 0),
      crossed: Number(crossings.messages ?? 0),
      watches: Number(crossings.watches ?? 0),
      answers: Number(crossings.answers ?? 0),
      "frames.sent": Number(frames.sent ?? 0),
      "frames.received": Number(frames.received ?? 0),
      "wire.sent": Number(frames.sentBytes ?? 0),
      "wire.received": Number(frames.receivedBytes ?? 0),
      "query.adds": Number(frames.adds ?? 0),
      "query.removes": Number(frames.removes ?? 0),
      "query.updates": Number(frames.updates ?? 0),
    };
  }

  async moving(): Promise<number> {
    const read = record(await this.device.frames()) ?? {};
    return Number(read.sent ?? 0) + Number(read.received ?? 0) + Number(read.messages ?? 0);
  }

  settled(): Promise<void> {
    return this.online && this.settling ? this.device.idle() : Promise.resolve();
  }

  get bytes(): number {
    return directory(dirname(this.path));
  }

  get live(): Promise<number> {
    return this.device.meter().then((read) => {
      const heap = record(read)?.heap;
      return Array.isArray(heap) ? Number(heap[2] ?? 0) : 0;
    });
  }
}

class PlainLane implements Lane {
  readonly name = "plain";
  readonly api = API.plain;
  private readonly wire = new Wire();
  private frames = { sent: 0, received: 0 };
  private socket: WebSocket | undefined;
  private client: ConvexClient;

  constructor(private readonly url: string) {
    this.client = this.fresh();
  }

  private fresh(): ConvexClient {
    const base = this.wire.socket(() => {});
    const remember = (socket: WebSocket) => {
      this.socket = socket;
    };
    const frames = this.frames;
    const counted = class extends base {
      constructor(url: string | URL, protocols?: string | string[]) {
        super(url, protocols);
        remember(this);
        this.addEventListener("message", () => {
          frames.received += 1;
        });
      }

      override send(data: Parameters<WebSocket["send"]>[0]): void {
        frames.sent += 1;
        super.send(data);
      }
    };
    return new ConvexClient(this.url, { webSocketConstructor: counted });
  }

  watch(
    reference: FunctionReference<"query">,
    args: Record<string, Value>,
    answered: (answer: unknown) => void,
    failed: (error: unknown) => void,
  ): () => void {
    return this.client.onUpdate(reference, args, answered, failed);
  }

  mutation(
    reference: FunctionReference<"mutation">,
    args: Record<string, Value>,
  ): Promise<unknown> {
    return this.client.mutation(reference, args);
  }

  async reconnect(): Promise<void> {
    await new Promise<void>((resolve) => {
      let dropped = false;
      const stop = this.client.subscribeToConnectionState((state) => {
        if (!state.isWebSocketConnected) dropped = true;
        else if (dropped) {
          stop();
          resolve();
        }
      });
      this.socket?.close();
    });
  }

  async reopen(): Promise<void> {
    await this.client.close();
    this.client = this.fresh();
  }

  close(): Promise<void> {
    return this.client.close();
  }

  totals(): Promise<Totals> {
    return Promise.resolve({
      "frames.sent": this.frames.sent,
      "frames.received": this.frames.received,
      "wire.sent": this.wire.sent,
      "wire.received": this.wire.received,
    });
  }

  moving(): Promise<number> {
    return Promise.resolve(this.frames.sent + this.frames.received);
  }

  settled(): Promise<void> {
    return Promise.resolve();
  }

  get bytes(): number {
    return 0;
  }
}

type Metered = Pick<Lane, "totals" | "moving" | "settled">;

const POSTS = `{
  globalThis.posts = 0;
  for (const target of [MessagePort, BroadcastChannel, Worker]) {
    const post = target.prototype.postMessage;
    target.prototype.postMessage = function (...args) {
      globalThis.posts += 1;
      return post.apply(this, args);
    };
  }
}`;

class Tabs implements Metered {
  constructor(readonly device: BrowserReplica) {}

  async totals(): Promise<Totals> {
    const read = await Promise.all(
      this.device.pages.map((page) =>
        page.evaluate(() => Number(Reflect.get(globalThis, "posts") ?? 0)),
      ),
    );
    return { crossed: read.reduce((sum, posted) => sum + posted, 0) };
  }

  async moving(): Promise<number> {
    return (await this.totals()).crossed ?? 0;
  }

  settled(): Promise<void> {
    return this.device.idle();
  }
}

class Held {
  value: unknown;
  private waiting: {
    reached: (value: unknown) => boolean;
    resolve: () => void;
    reject: (error: unknown) => void;
  }[] = [];
  readonly stop: () => void;

  constructor(
    lane: Pick<Lane, "watch">,
    reference: FunctionReference<"query">,
    args: Record<string, Value>,
    private readonly heard: () => void = () => {},
  ) {
    this.stop = lane.watch(
      reference,
      args,
      (answer) => {
        this.value = answer;
        this.heard();
        this.waiting = this.waiting.filter((waiter) => {
          if (!waiter.reached(answer)) return true;
          waiter.resolve();
          return false;
        });
      },
      (error) => {
        for (const waiter of this.waiting.splice(0)) waiter.reject(error);
      },
    );
  }

  until(reached: (value: unknown) => boolean): Promise<void> {
    if (this.value !== undefined && reached(this.value)) return Promise.resolve();
    return new Promise((resolve, reject) => this.waiting.push({ reached, resolve, reject }));
  }
}

const rowsOf = (answer: unknown): readonly unknown[] => {
  if (Array.isArray(answer)) return answer;
  const page = record(answer)?.page;
  return Array.isArray(page) ? page : [];
};

const shows = (n: number, body: string) => (answer: unknown) =>
  rowsOf(answer).some((row) => {
    const held = record(row);
    return held?.n === n && held.body === body;
  });

interface Sample {
  readonly work: Totals;
  readonly ms: number;
  readonly by: Record<string, number>;
}

interface Result {
  shape: string;
  op: string;
  lane: Name;
  size: number;
  unit: string;
  count: number;
  mean: Totals;
  ms: { p50: number; max: number; mean: number };
  by: Record<string, number>;
  state?: Record<string, number>;
}

class Meter {
  callbacks = 0;
  private readonly allocations = new Allocations();
  deployment = true;

  constructor(
    private readonly marks: Marks,
    private readonly hosted: ConvexHttpClient,
  ) {}

  private fence(): Promise<number> {
    return this.marks.fence(this.hosted);
  }

  private allocator: Totals = {};

  private async read(lanes: readonly Metered[]): Promise<Totals> {
    const totals: Totals = {};
    const read = await Promise.all(lanes.map((lane) => lane.totals().catch(() => this.allocator)));
    for (const each of read)
      for (const [name, value] of Object.entries(each)) totals[name] = (totals[name] ?? 0) + value;
    this.allocator = {
      "rust.bytes": read[0]?.["rust.bytes"] ?? 0,
      "rust.blocks": read[0]?.["rust.blocks"] ?? 0,
    };
    return { ...totals, ...this.allocator };
  }

  private async quiet(lanes: readonly Metered[]): Promise<void> {
    await Promise.all(lanes.map((lane) => lane.settled()));
    if (!this.deployment) return;
    const moving = () => Promise.all(lanes.map((lane) => lane.moving()));
    let before = (await moving()).join();
    for (let round = 0; round < 8; round += 1) {
      await this.fence();
      const after = (await moving()).join();
      if (after === before) return;
      before = after;
    }
  }

  private spent(since: number): { work: Totals; by: Record<string, number> } {
    const work: Totals = {};
    const by: Record<string, number> = {};
    const add = (name: string, value: number) => {
      work[name] = (work[name] ?? 0) + value;
    };
    for (const event of this.marks.lines(since)) {
      if (event.identifier === "sequencer:mark" || event.error != null) continue;
      if (event.cachedResult === true) {
        add("runs.cached", 1);
        continue;
      }
      const inside = event.componentPath != null;
      add(inside ? "runs.component" : "runs", 1);
      const name = `${inside ? `${String(event.componentPath)}/` : ""}${String(event.identifier)}`;
      by[name] = (by[name] ?? 0) + 1;
      if (inside) continue;
      const usage = record(event.usageStats) ?? {};
      for (const [counter, key] of Object.entries(USAGE)) add(counter, Number(usage[key] ?? 0));
    }
    return { work, by };
  }

  async take(
    lanes: readonly Metered[],
    op: () => Promise<unknown>,
    fresh = false,
  ): Promise<Sample> {
    const since = this.deployment ? await this.fence() : 0;
    const before = await this.read(lanes);
    const client = this.allocations.read();
    const callbacks = this.callbacks;
    const started = performance.now();
    await op();
    const ms = performance.now() - started;
    await Promise.all(lanes.map((lane) => lane.settled()));
    const clientJs = this.allocations.read() - client;
    await this.quiet(lanes);
    const after = await this.read(lanes);
    const work: Totals = { "client.js": clientJs, callbacks: this.callbacks - callbacks };
    for (const [name, value] of Object.entries(after))
      work[name] = value - (fresh && !CONTINUING.has(name) ? 0 : (before[name] ?? 0));
    const { work: deployed, by } = this.deployment ? this.spent(since) : { work: {}, by: {} };
    return { work: { ...work, ...deployed }, ms, by };
  }

  async client(op: () => void): Promise<{ bytes: number; ms: number }> {
    const before = this.allocations.read();
    const started = performance.now();
    op();
    const ms = performance.now() - started;
    return { bytes: this.allocations.read() - before, ms };
  }
}

const median = (values: readonly number[]): number =>
  [...values].sort((a, b) => a - b)[values.length >> 1] ?? 0;

const mean = (samples: readonly Sample[], count: number): Totals => {
  const totals: Totals = {};
  for (const sample of samples)
    for (const [name, value] of Object.entries(sample.work))
      totals[name] = (totals[name] ?? 0) + value;
  return Object.fromEntries(Object.entries(totals).map(([name, value]) => [name, value / count]));
};

const FIGURES: readonly (readonly [string, string])[] = [
  ["ms", "ms"],
  ["client.js", "client JS bytes"],
  ["store.js", "store-thread JS bytes"],
  ["rust.bytes", "Rust bytes allocated"],
  ["rust.blocks", "Rust allocations"],
  ["calls", "store calls"],
  ["store.bytes", "store call bytes"],
  ["reads", "core reads"],
  ["pages", "core pages"],
  ["decoded", "core rows decoded"],
  ["lsm.ops", "engine operations"],
  ["lsm.steps", "engine steps"],
  ["lsm.misses", "engine block misses"],
  ["crossed", "thread messages"],
  ["answers", "answers crossed"],
  ["callbacks", "watch callbacks"],
  ["frames.sent", "frames sent"],
  ["frames.received", "frames received"],
  ["wire.sent", "bytes sent"],
  ["wire.received", "bytes received"],
  ["query.adds", "subscriptions added"],
  ["query.updates", "query results received"],
  ["runs", "deployment runs"],
  ["runs.component", "component runs"],
  ["docs.read", "documents read"],
  ["docs.written", "documents written"],
  ["docs.read.bytes", "bytes read"],
  ["docs.written.bytes", "bytes written"],
];

export class ShapesCheck {
  private readonly results: Result[] = [];
  private readonly failures: string[] = [];
  private readonly run_id = crypto.randomUUID().slice(0, 8);
  private readonly hosted: ConvexHttpClient;
  private readonly factors: number[];
  private readonly seeded = new Map<string, number>();
  private meter!: Meter;
  private store = 0;
  private stage = "start";

  constructor(
    private readonly setting: Setting,
    private readonly browser?: { readonly name: string; readonly built: string },
  ) {
    this.hosted = new ConvexHttpClient(setting.url);
    this.factors = (process.env.EMBEDDED_SHAPES_SIZES ?? "1,10,100").split(",").map(Number);
  }

  private sized(base: number): number[] {
    return this.factors.map((factor) => base * factor);
  }

  private embedded(online = true, down = false, name = `s${(this.store += 1)}`): EmbeddedLane {
    const path = join(this.setting.stores, `shapes-${this.run_id}`, name, "store.db");
    mkdirSync(dirname(path), { recursive: true });
    return new EmbeddedLane(path, this.setting.url, online, down);
  }

  private async lanes(): Promise<Lane[]> {
    const device = this.embedded();
    await device.open();
    await device.settled();
    return [device, new PlainLane(this.setting.url)];
  }

  private report(
    shape: string,
    op: string,
    lane: Name,
    size: number,
    unit: string,
    samples: readonly Sample[],
    count: number,
    state?: Record<string, number>,
  ): void {
    const by: Record<string, number> = {};
    for (const sample of samples)
      for (const [name, value] of Object.entries(sample.by))
        by[name] = (by[name] ?? 0) + value / count;
    const times = samples.map((sample) => sample.ms);
    this.results.push({
      shape,
      op,
      lane,
      size,
      unit,
      count,
      mean: mean(samples, count),
      ms: {
        p50: median(times) / (count / samples.length),
        max: Math.max(...times) / (count / samples.length),
        mean: times.reduce((sum, time) => sum + time, 0) / count,
      },
      by,
      ...(state === undefined ? {} : { state }),
    });
    this.flush();
    console.log(
      `${shape} ${op} ${lane} ${size}: ${(times.reduce((a, b) => a + b, 0) / count).toFixed(2)} ms/${unit}`,
    );
  }

  private flush(): void {
    const { out, scale } = this.setting;
    if (out === undefined) return;
    const path = `${out}.backend.${scale}.shapes.json`;
    mkdirSync(dirname(path), { recursive: true });
    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "shapes",
      phase: "once",
      ops: this.results.length,
      ms: 0,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    writeFileSync(
      path,
      JSON.stringify(
        {
          browser: "node",
          rows: [row],
          scale,
          results: this.results,
          check: { pass: this.failures.length === 0, failures: this.failures },
        },
        null,
        1,
      ),
    );
  }

  private async state(lane: Lane): Promise<Record<string, number>> {
    const memory = Footprint.read();
    return {
      "store.disk": lane.bytes,
      "rust.live": lane instanceof EmbeddedLane ? await lane.live : 0,
      footprint: memory.footprint ?? 0,
      rss: memory.rss,
      "client.heap": memory.heapUsed,
    };
  }

  private async rows(lane: Name, count: number): Promise<string> {
    const run = `${this.run_id}:${lane}`;
    const from = this.seeded.get(run) ?? 0;
    const { seed } = API[lane];
    for (let at = from; at < count; at += SEED) {
      const args = { run, count: Math.min(SEED, count - at), bytes: BODY, from: at };
      while (
        await this.hosted.mutation(seed, args).then(
          () => false,
          (error: unknown) => {
            if (String(error).includes("TooManyWrites")) return true;
            throw error;
          },
        )
      )
        await new Promise((resolve) => setTimeout(resolve, 1000));
    }
    this.seeded.set(run, Math.max(from, count));
    return run;
  }

  /**
   * The cursor `past` rows into a run. A device's cursor is the deployment's answer to a device, so
   * a device's reads come from a device of their own that holds nothing the lane does.
   */
  private async cursor(
    lane: Lane,
    scout: Replica,
    run: string,
    past: number,
  ): Promise<string | null> {
    let cursor: string | null = null;
    for (let left = past; left > 0;) {
      const numItems = Math.min(left, 4096);
      const args = { run, paginationOpts: { numItems, cursor } };
      const answer: unknown =
        lane.name === "embedded"
          ? await scout.query(lane.api.paged, args)
          : await this.hosted.query(lane.api.paged, args);
      const next = record(answer)?.continueCursor;
      cursor = typeof next === "string" ? next : null;
      left -= numItems;
    }
    return cursor;
  }

  private held(
    lane: Pick<Lane, "watch">,
    reference: FunctionReference<"query">,
    args: Record<string, Value>,
  ): Held {
    return new Held(lane, reference, args, () => {
      this.meter.callbacks += 1;
    });
  }

  private edit = 0;

  private body(): string {
    return `edit ${(this.edit += 1)}`.padEnd(BODY, "e");
  }

  private async table(): Promise<void> {
    for (const size of this.sized(1000)) {
      for (const lane of await this.lanes()) {
        this.stage = `table ${lane.name} ${size}`;
        const { api } = lane;
        const run = await this.rows(lane.name, size);
        const paged = (cursor: string | null): Record<string, Value> => ({
          run,
          paginationOpts: { numItems: PAGE, cursor },
        });
        const firsts: Sample[] = [];
        let first: Held | undefined;
        firsts.push(
          await this.meter.take([lane], async () => {
            first = this.held(lane, api.paged, paged(null));
            await first.until((answer) => rowsOf(answer).length === PAGE);
          }),
        );
        this.report("table", "first page", lane.name, size, "page", firsts, 1);

        const scout = this.embedded();
        await scout.open();
        await scout.settled();
        const cursors = [await this.cursor(lane, scout.device, run, size >> 1)];
        for (let k = 1; k < 5; k += 1)
          cursors.push(await this.cursor(lane, scout.device, run, (size >> 1) + k * PAGE));
        await scout.close();
        const later: Sample[] = [];
        for (const cursor of cursors)
          later.push(
            await this.meter.take([lane], async () => {
              await this.held(lane, api.paged, paged(cursor)).until(
                (answer) => rowsOf(answer).length === PAGE,
              );
            }),
          );
        this.report("table", "later page", lane.name, size, "page", later, later.length);

        const change: Sample[] = [];
        for (let k = 0; k < 5; k += 1) {
          const body = this.body();
          change.push(
            await this.meter.take([lane], async () => {
              await this.hosted.mutation(api.bump, { run, n: k, body });
              await first?.until(shows(k, body));
            }),
          );
        }
        this.report("table", "change a held row", lane.name, size, "change", change, 5);

        const far: Sample[] = [];
        for (let k = 0; k < 5; k += 1) {
          const body = this.body();
          far.push(
            await this.meter.take([lane], async () => {
              await this.hosted.mutation(api.bump, { run, n: size - 1 - k, body });
            }),
          );
        }
        this.report("table", "change a row not held", lane.name, size, "change", far, 5);

        const own: Sample[] = [];
        for (let k = 5; k < 10; k += 1) {
          const body = this.body();
          own.push(
            await this.meter.take([lane], async () => {
              await lane.mutation(api.bump, { run, n: k, body });
              await first?.until(shows(k, body));
            }),
          );
        }
        this.report("table", "own write", lane.name, size, "write", own, 5);

        const reopen: Sample[] = [];
        for (let k = 0; k < 3; k += 1) {
          reopen.push(
            await this.meter.take(
              [lane],
              async () => {
                await lane.reopen();
                await lane.settled();
                await this.held(lane, api.paged, paged(null)).until(
                  (answer) => rowsOf(answer).length === PAGE,
                );
              },
              lane.name === "embedded",
            ),
          );
        }
        this.report(
          "table",
          "reopen",
          lane.name,
          size,
          "reopen",
          reopen,
          3,
          await this.state(lane),
        );
        await lane.close();
      }
    }
  }

  private async answer(): Promise<void> {
    for (const size of this.sized(PAGE)) {
      for (const lane of await this.lanes()) {
        this.stage = `answer ${lane.name} ${size}`;
        const { api } = lane;
        const run = await this.rows(lane.name, size);
        let held: Held | undefined;
        const first = await this.meter.take([lane], async () => {
          held = this.held(lane, api.paged, {
            run,
            paginationOpts: { numItems: size, cursor: null },
          });
          await held.until((answer) => rowsOf(answer).length === size);
        });
        this.report("answer", "first answer", lane.name, size, "row", [first], size);

        const change: Sample[] = [];
        for (let k = 0; k < 5; k += 1) {
          const body = this.body();
          change.push(
            await this.meter.take([lane], async () => {
              await this.hosted.mutation(api.bump, { run, n: size >> 1, body });
              await held?.until(shows(size >> 1, body));
            }),
          );
        }
        this.report("answer", "change a held row", lane.name, size, "change", change, 5);

        const own: Sample[] = [];
        for (let k = 0; k < 5; k += 1) {
          const body = this.body();
          own.push(
            await this.meter.take([lane], async () => {
              await lane.mutation(api.bump, { run, n: (size >> 1) + 1, body });
              await held?.until(shows((size >> 1) + 1, body));
            }),
          );
        }
        this.report("answer", "own write", lane.name, size, "write", own, 5);
        await lane.close();
      }
    }
  }

  private async depth(): Promise<void> {
    const checkpoints = this.sized(10);
    const top = checkpoints.at(-1) ?? 0;
    for (const lane of await this.lanes()) {
      const { api } = lane;
      const run = await this.rows(lane.name, top * PAGE + 6 * PAGE);
      const pages: Held[] = [];
      const cursors: (string | null)[] = [null];
      const argsAt = (k: number): Record<string, Value> => ({
        run,
        paginationOpts: { numItems: PAGE, cursor: cursors[k] ?? null },
      });
      const load = async (): Promise<void> => {
        const k = pages.length;
        const page = this.held(lane, api.paged, argsAt(k));
        pages.push(page);
        await page.until((answer) => rowsOf(answer).length === PAGE);
        const next = record(page.value)?.continueCursor;
        cursors[k + 1] = typeof next === "string" ? next : null;
      };
      const list = (): unknown[] => {
        const items: unknown[] = [];
        for (const page of pages) items.push(...rowsOf(page.value));
        return items;
      };
      for (const size of checkpoints) {
        this.stage = `depth ${lane.name} ${size}`;
        while (pages.length < size) await load();
        const loads: Sample[] = [];
        for (let k = 0; k < 5; k += 1) loads.push(await this.meter.take([lane], load));
        this.report("depth", "load the next page", lane.name, size, "page", loads, 5);

        const built = await this.meter.client(() => void list());
        this.results.push({
          shape: "depth",
          op: "build the delivered list",
          lane: lane.name,
          size,
          unit: "build",
          count: 1,
          mean: { "client.js": built.bytes, rows: pages.length * PAGE },
          ms: { p50: built.ms, max: built.ms, mean: built.ms },
          by: {},
        });

        const middle = pages.length >> 1;
        const at = middle * PAGE + (PAGE >> 1);
        const change: Sample[] = [];
        for (let k = 0; k < 5; k += 1) {
          const body = this.body();
          change.push(
            await this.meter.take([lane], async () => {
              await this.hosted.mutation(api.bump, { run, n: at, body });
              await pages[middle]?.until(shows(at, body));
            }),
          );
        }
        this.report(
          "depth",
          "change a row of the middle page",
          lane.name,
          size,
          "change",
          change,
          5,
        );

        const own: Sample[] = [];
        for (let k = 0; k < 5; k += 1) {
          const body = this.body();
          own.push(
            await this.meter.take([lane], async () => {
              await lane.mutation(api.bump, { run, n: at, body });
              await pages[middle]?.until(shows(at, body));
            }),
          );
        }
        this.report("depth", "own write in the middle page", lane.name, size, "write", own, 5);

        const reconnect = await this.meter.take([lane], async () => {
          await lane.reconnect();
          await lane.settled();
        });
        this.report("depth", "reconnect", lane.name, size, "page held", [reconnect], pages.length);

        const reopen = await this.meter.take(
          [lane],
          async () => {
            await lane.reopen();
            pages.length = 0;
            const held = cursors
              .slice(0, cursors.length - 1)
              .map((_, k) => this.held(lane, api.paged, argsAt(k)));
            pages.push(...held);
            await Promise.all(
              held.map((page) => page.until((answer) => rowsOf(answer).length === PAGE)),
            );
          },
          lane.name === "embedded",
        );
        this.report(
          "depth",
          "reopen",
          lane.name,
          size,
          "page held",
          [reopen],
          pages.length,
          await this.state(lane),
        );
      }
      const left = pages.length;
      const leave = await this.meter.take([lane], () => {
        for (const page of pages) page.stop();
        return lane.settled();
      });
      this.report("depth", "leave them all", lane.name, left, "page held", [leave], left, {
        ...(await this.state(lane)),
      });
      await lane.close();
    }
  }

  /** A device's resident Rust bytes by part: open, rows held, every page left. */
  private async resident(): Promise<void> {
    const sizes = this.sized(10);
    const run = await this.rows("embedded", (sizes.at(-1) ?? 0) * PAGE + 6 * PAGE);
    const measured = async (op: string, size: number, pages: number, leave: boolean) => {
      this.stage = `resident ${op} ${size}`;
      const lane = this.embedded();
      await lane.open();
      await lane.settled();
      const held: Held[] = [];
      let cursor: string | null = null;
      while (held.length < pages) {
        const page = this.held(lane, API.embedded.paged, {
          run,
          paginationOpts: { numItems: PAGE, cursor },
        });
        held.push(page);
        await page.until((answer) => rowsOf(answer).length === PAGE);
        const next = record(page.value)?.continueCursor;
        cursor = typeof next === "string" ? next : null;
      }
      if (leave) for (const page of held) page.stop();
      await lane.settled();
      const state = await this.state(lane);
      const parts = record(await lane.device.parts()) ?? {};
      const by: Record<string, number> = {};
      for (const [name, bytes] of Object.entries(parts)) by[name] = Number(bytes);
      this.results.push({
        shape: "resident",
        op,
        lane: "embedded",
        size,
        unit: "store",
        count: 1,
        mean: by,
        ms: { p50: 0, max: 0, mean: 0 },
        by: {},
        state,
      });
      this.flush();
      console.log(`resident ${op} ${size}: ${JSON.stringify(by)}`);
      await lane.close().catch((error: unknown) => {
        if (record(error)?.name !== "ConvexEmbeddedClosedError") throw error;
      });
    };
    await measured("open, nothing held", 0, 0, false);
    for (const size of sizes) {
      await measured("rows held", size * PAGE, size, false);
      await measured("every page left", size * PAGE, size, true);
    }
  }

  private async queries(): Promise<void> {
    for (const size of this.sized(10)) {
      for (const lane of await this.lanes()) {
        this.stage = `queries ${lane.name} ${size}`;
        const { api } = lane;
        const run = await this.rows(lane.name, size * QUERY_ROWS);
        const held: Held[] = [];
        const open = await this.meter.take([lane], async () => {
          for (let k = 0; k < size; k += 1)
            held.push(
              this.held(lane, api.window, {
                run,
                lo: k * QUERY_ROWS,
                hi: (k + 1) * QUERY_ROWS,
              }),
            );
          await Promise.all(
            held.map((each) => each.until((answer) => rowsOf(answer).length === QUERY_ROWS)),
          );
        });
        this.report("queries", "open them all", lane.name, size, "query", [open], size);

        const change: Sample[] = [];
        for (let k = 0; k < 5; k += 1) {
          const body = this.body();
          const at = (size >> 1) * QUERY_ROWS;
          change.push(
            await this.meter.take([lane], async () => {
              await this.hosted.mutation(api.bump, { run, n: at, body });
              await held[size >> 1]?.until(shows(at, body));
            }),
          );
        }
        this.report("queries", "one change, one query", lane.name, size, "change", change, 5);

        const reconnect = await this.meter.take([lane], async () => {
          await lane.reconnect();
          await lane.settled();
        });
        this.report("queries", "reconnect", lane.name, size, "query", [reconnect], size);

        const leave = await this.meter.take([lane], () => {
          for (const each of held) each.stop();
          return Promise.resolve();
        });
        this.report(
          "queries",
          "leave them all",
          lane.name,
          size,
          "query",
          [leave],
          size,
          await this.state(lane),
        );
        await lane.close();
      }
    }
  }

  private async pending(): Promise<void> {
    for (const kind of ["insert", "rewrite"] as const) {
      for (const size of this.sized(100)) {
        this.stage = `pending ${kind} ${size}`;
        const name = `pending-${kind}-${size}`;
        const device = this.embedded(true, false, name);
        await device.open();
        await device.settled();
        const run = `${this.run_id}:${name}`;
        await this.hosted.mutation(API.embedded.seed, { run, count: PAGE, bytes: BODY });
        const held = this.held(device, API.embedded.window, { run, lo: 0, hi: PAGE });
        await held.until((answer) => rowsOf(answer).length === PAGE);
        await device.settled();
        device.device.network.cut();
        await device.device.replication((state) => state.status !== "online");
        this.meter.deployment = false;
        const write = (k: number) =>
          kind === "insert"
            ? device.mutation(API.embedded.seed, {
                run,
                count: 1,
                bytes: BODY,
                from: PAGE + k,
              })
            : device.mutation(API.embedded.bump, { run, n: k % PAGE, body: this.body() });
        const decile = Math.max(1, Math.floor(size / 10));
        device.settling = false;
        const commits: Sample[] = [];
        for (let d = 0; d < 10; d += 1) {
          const sample = await this.meter.take([device], async () => {
            for (let k = d * decile; k < (d + 1) * decile; k += 1) await write(k);
          });
          commits.push(sample);
          if (d === 0 || d === 9)
            this.report(
              `pending ${kind}`,
              d === 0 ? "commit, first decile" : "commit, last decile",
              "embedded",
              size,
              "write",
              [sample],
              decile,
            );
        }
        this.report(
          `pending ${kind}`,
          "commit, all",
          "embedded",
          size,
          "write",
          commits,
          decile * 10,
        );

        await device.device.close();
        const reopened = new EmbeddedLane(device.path, this.setting.url, true, true);
        reopened.settling = false;
        const reopen = await this.meter.take(
          [reopened],
          async () => {
            await reopened.open();
            await this.held(reopened, API.embedded.window, { run, lo: 0, hi: PAGE }).until(
              (answer) => rowsOf(answer).length === PAGE,
            );
          },
          true,
        );
        this.report(
          `pending ${kind}`,
          "reopen with them pending",
          "embedded",
          size,
          "write",
          [reopen],
          decile * 10,
        );
        this.meter.deployment = true;
        reopened.settling = true;
        const drain = await this.meter.take([reopened], async () => {
          reopened.device.network.raise();
          await reopened.device.idle();
        });
        this.report(
          `pending ${kind}`,
          "drain",
          "embedded",
          size,
          "write",
          [drain],
          decile * 10,
          await this.state(reopened),
        );
        await reopened.close();
      }
    }
  }

  private async session(): Promise<void> {
    const total = Number(process.env.EMBEDDED_SHAPES_SESSION ?? 100_000);
    this.stage = "session";
    const device = this.embedded();
    await device.open();
    await device.settled();
    const run = `${this.run_id}:session`;
    const held_rows = PAGE * 4;
    await this.hosted.mutation(API.embedded.seed, { run, count: held_rows, bytes: BODY });
    const held = this.held(device, API.embedded.window, { run, lo: 0, hi: held_rows });
    await held.until((answer) => rowsOf(answer).length === held_rows);
    await device.settled();
    const decile = Math.floor(total / 10);
    let inserted = 0;
    let removed = 0;
    const op = async (k: number): Promise<void> => {
      const kind = k % 20;
      if (kind < 14)
        await device.mutation(API.embedded.bump, { run, n: k % held_rows, body: this.body() });
      else if (kind < 17) {
        await device.mutation(API.embedded.seed, {
          run,
          count: 1,
          bytes: BODY,
          from: held_rows + inserted,
        });
        inserted += 1;
      } else if (kind < 19 && removed < inserted) {
        await device.mutation(mutation("watch:drop"), { run, n: held_rows + removed });
        removed += 1;
      } else await device.device.query(API.embedded.window, { run, lo: 0, hi: PAGE });
    };
    for (let d = 0; d < 10; d += 1) {
      const times: number[] = [];
      const sample = await this.meter.take([device], async () => {
        for (let k = d * decile; k < (d + 1) * decile; k += 1) {
          const started = performance.now();
          await op(k);
          times.push(performance.now() - started);
          if (k % 256 === 255) await device.settled();
        }
      });
      times.sort((a, b) => a - b);
      this.report("session", `decile ${d + 1}`, "embedded", d + 1, "operation", [sample], decile, {
        ...(await this.state(device)),
        "op.p50": times[times.length >> 1] ?? 0,
        "op.p99": times[Math.floor(times.length * 0.99)] ?? 0,
        "op.max": times.at(-1) ?? 0,
      });
    }
    const reopen = await this.meter.take(
      [device],
      async () => {
        await device.reopen();
        await device.settled();
        await this.held(device, API.embedded.window, { run, lo: 0, hi: held_rows }).until(
          (answer) => rowsOf(answer).length === held_rows,
        );
      },
      true,
    );
    this.report("session", "reopen at the end", "embedded", total, "reopen", [reopen], 1);
    await device.close();
  }

  private async stored(): Promise<void> {
    this.meter.deployment = false;
    const BATCH = 2000;
    const ROW = 200;
    const probe = async (
      shape: string,
      size: number,
      device: EmbeddedLane,
      run: string,
      n: number,
    ): Promise<void> => {
      const point = await this.meter.take([device], async () => {
        for (let k = 0; k < 20; k += 1) await device.device.query(LOCAL.point, { run, n });
      });
      this.report(shape, "point read", "embedded", size, "read", [point], 20);
      const page = await this.meter.take([device], async () => {
        for (let k = 0; k < 20; k += 1)
          await device.device.query(LOCAL.page, {
            run,
            paginationOpts: { numItems: PAGE, cursor: null },
          });
      });
      this.report(shape, "first page read", "embedded", size, "read", [page], 20);
      const write = await this.meter.take([device], async () => {
        for (let k = 0; k < 20; k += 1) {
          await device.mutation(LOCAL.overwrite, { run, n, times: 1, stamp: k, bytes: ROW });
          await device.device.flush();
        }
      });
      this.report(shape, "one write, flushed", "embedded", size, "write", [write], 20);
      for (let k = 1; k <= 5; k += 1) {
        const reopen = await this.meter.take(
          [device],
          async () => {
            await device.reopen();
            await device.device.query(LOCAL.point, { run, n });
          },
          true,
        );
        this.report(
          shape,
          `reopen ${k}, first read`,
          "embedded",
          size,
          "reopen",
          [reopen],
          1,
          await this.state(device),
        );
      }
      const after = await this.meter.take([device], async () => {
        for (let k = 0; k < 20; k += 1)
          await device.device.query(LOCAL.page, {
            run,
            paginationOpts: { numItems: PAGE, cursor: null },
          });
      });
      this.report(shape, "first page read, reopened", "embedded", size, "read", [after], 20);
    };
    const build = async (
      shape: string,
      size: number,
      write: (at: number, count: number) => Promise<unknown>,
      device: EmbeddedLane,
    ): Promise<void> => {
      const decile = Math.max(1, Math.floor(size / 10));
      for (let d = 0; d < 10; d += 1) {
        const sample = await this.meter.take([device], async () => {
          for (let at = d * decile; at < (d + 1) * decile; at += BATCH)
            await write(at, Math.min(BATCH, (d + 1) * decile - at));
        });
        if (d === 0 || d === 9)
          this.report(shape, `build, decile ${d + 1}`, "embedded", size, "row", [sample], decile);
      }
    };
    for (const size of this.sized(10_000)) {
      this.stage = `store live ${size}`;
      const live = this.embedded(false);
      await live.open();
      const run = `${this.run_id}:live`;
      await build(
        "store: live rows",
        size,
        (from, count) => live.mutation(LOCAL.insert, { run, from, count, bytes: ROW }),
        live,
      );
      await probe("store: live rows", size, live, run, size >> 1);
      await live.close();

      this.stage = `store history ${size}`;
      const history = this.embedded(false);
      await history.open();
      const one = `${this.run_id}:history`;
      await history.mutation(LOCAL.insert, { run: one, from: 0, count: PAGE, bytes: ROW });
      await build(
        "store: overwrites of one row",
        size,
        (stamp, times) =>
          history.mutation(LOCAL.overwrite, { run: one, n: 0, times, stamp, bytes: ROW }),
        history,
      );
      await probe("store: overwrites of one row", size, history, one, 0);
      await history.close();

      this.stage = `store tombstones ${size}`;
      const tombs = this.embedded(false);
      await tombs.open();
      const dead = `${this.run_id}:tombs`;
      for (let at = 0; at < size + PAGE; at += BATCH)
        await tombs.mutation(LOCAL.insert, {
          run: dead,
          from: at,
          count: Math.min(BATCH, size + PAGE - at),
          bytes: ROW,
        });
      await build(
        "store: tombstones before the page",
        size,
        (from, count) => tombs.mutation(LOCAL.remove, { run: dead, from, count }),
        tombs,
      );
      await probe("store: tombstones before the page", size, tombs, dead, size + 1);
      await tombs.close();
    }
    this.meter.deployment = true;
  }

  private async fields(): Promise<void> {
    const shaped: { name: string; size: number; make: (n: number) => Record<string, Value> }[] = [
      ...[1, 10, 100, 1000].map((kib) => ({
        name: "row bytes (KB)",
        size: kib,
        make: (n: number) => ({ tag: `row ${n}`, text: "x".repeat(kib * 1000 - 200) }),
      })),
      ...[8, 80, 1000].map((count) => ({
        name: "fields per row",
        size: count,
        make: (n: number) =>
          Object.fromEntries(
            Array.from({ length: count }, (_, k) => [`f${k}`, `${n}:${k}`]),
          ) as Record<string, Value>,
      })),
    ];
    for (const { name, size, make } of shaped) {
      for (const lane of await this.lanes()) {
        this.stage = `fields ${name} ${lane.name} ${size}`;
        const { api } = lane;
        const run = `${this.run_id}:fields:${name}:${size}`;
        for (let n = 0; n < FIELD_ROWS; n += 1)
          await this.hosted.mutation(api.fieldsSeed, { run, n, fields: make(n) });
        const args = { run, paginationOpts: { numItems: FIELD_ROWS, cursor: null } };
        let page: Held | undefined;
        const first = await this.meter.take([lane], async () => {
          page = this.held(lane, api.fieldsPage, args);
          await page.until((answer) => rowsOf(answer).length === FIELD_ROWS);
        });
        this.report(
          `row shape: ${name}`,
          "first page",
          lane.name,
          size,
          "row",
          [first],
          FIELD_ROWS,
        );
        const showing = (stamp: string) => (answer: unknown) =>
          rowsOf(answer).some((row) => record(record(row)?.fields)?.stamp === stamp);
        const change: Sample[] = [];
        for (let k = 0; k < 5; k += 1) {
          const stamp = this.body();
          change.push(
            await this.meter.take([lane], async () => {
              await this.hosted.mutation(api.fieldsSet, { run, n: 1, key: "stamp", value: stamp });
              await page?.until(showing(stamp));
            }),
          );
        }
        this.report(
          `row shape: ${name}`,
          "one field changes",
          lane.name,
          size,
          "change",
          change,
          5,
        );
        const own: Sample[] = [];
        for (let k = 0; k < 5; k += 1) {
          const stamp = this.body();
          own.push(
            await this.meter.take([lane], async () => {
              await lane.mutation(api.fieldsSet, { run, n: 2, key: "stamp", value: stamp });
              await page?.until(showing(stamp));
            }),
          );
        }
        this.report(
          `row shape: ${name}`,
          "own write of one field",
          lane.name,
          size,
          "write",
          own,
          5,
        );
        const reopen = await this.meter.take(
          [lane],
          async () => {
            await lane.reopen();
            await lane.settled();
            await this.held(lane, api.fieldsPage, args).until(
              (answer) => rowsOf(answer).length === FIELD_ROWS,
            );
          },
          lane.name === "embedded",
        );
        this.report(
          `row shape: ${name}`,
          "reopen",
          lane.name,
          size,
          "reopen",
          [reopen],
          1,
          await this.state(lane),
        );
        await lane.close();
      }
    }
  }

  private async watchers(): Promise<void> {
    for (const size of this.sized(10)) {
      for (const lane of await this.lanes()) {
        this.stage = `watchers ${lane.name} ${size}`;
        const { api } = lane;
        const run = await this.rows(lane.name, PAGE);
        const args = { run, lo: 0, hi: PAGE };
        const held: Held[] = [];
        const open = await this.meter.take([lane], async () => {
          for (let k = 0; k < size; k += 1) held.push(this.held(lane, api.window, args));
          await Promise.all(
            held.map((each) => each.until((answer) => rowsOf(answer).length === PAGE)),
          );
        });
        this.report("watchers", "open them all", lane.name, size, "watcher", [open], size);
        const change: Sample[] = [];
        for (let k = 0; k < 5; k += 1) {
          const body = this.body();
          change.push(
            await this.meter.take([lane], async () => {
              await this.hosted.mutation(api.bump, { run, n: 5, body });
              await Promise.all(held.map((each) => each.until(shows(5, body))));
            }),
          );
        }
        this.report("watchers", "one change", lane.name, size, "change", change, 5);
        const leave = await this.meter.take([lane], () => {
          for (const each of held) each.stop();
          return Promise.resolve();
        });
        this.report(
          "watchers",
          "leave them all",
          lane.name,
          size,
          "watcher",
          [leave],
          size,
          await this.state(lane),
        );
        await lane.close();
      }
    }
  }

  private async clients(): Promise<void> {
    for (const size of this.sized(1)) {
      for (const side of ["embedded", "plain"] as const) {
        this.stage = `clients ${side} ${size}`;
        const lanes: Lane[] = [];
        for (let c = 0; c < size; c += 1) {
          if (side === "plain") lanes.push(new PlainLane(this.setting.url));
          else {
            const device = this.embedded();
            await device.open();
            await device.settled();
            lanes.push(device);
          }
        }
        const api = API[side];
        const base = `${this.run_id}:clients:${side}:${size}`;
        for (let c = 0; c < size; c += 1)
          await this.hosted.mutation(api.seed, { run: `${base}:${c}`, count: PAGE, bytes: BODY });
        await this.hosted.mutation(api.seed, { run: `${base}:all`, count: PAGE, bytes: BODY });
        const own = lanes.map((lane, c) =>
          this.held(lane, api.window, { run: `${base}:${c}`, lo: 0, hi: PAGE }),
        );
        const shared = lanes.map((lane) =>
          this.held(lane, api.window, { run: `${base}:all`, lo: 0, hi: PAGE }),
        );
        await Promise.all(
          [...own, ...shared].map((each) => each.until((answer) => rowsOf(answer).length === PAGE)),
        );
        const change = await this.meter.take(lanes, async () => {
          await Promise.all(
            lanes.map(async (lane, c) => {
              const body = this.body();
              await lane.mutation(api.bump, { run: `${base}:${c}`, n: 3, body });
              await own[c]?.until(shows(3, body));
            }),
          );
        });
        this.report("clients", "each writes its own rows", side, size, "client", [change], size);
        const body = this.body();
        const fan = await this.meter.take(lanes, async () => {
          await this.hosted.mutation(api.bump, { run: `${base}:all`, n: 3, body });
          await Promise.all(shared.map((each) => each.until(shows(3, body))));
        });
        const [first] = lanes;
        this.report(
          "clients",
          "one change, every client holds it",
          side,
          size,
          "client",
          [fan],
          size,
          first === undefined ? undefined : await this.state(first),
        );
        for (const lane of lanes) await lane.close();
      }
    }
  }

  private async tabs(): Promise<void> {
    const { browser } = this;
    if (browser === undefined) return;
    const api = API.embedded;
    for (const size of [1, 2, 4, 8, 16]) {
      this.stage = `tabs ${size}`;
      const profile = join(this.setting.stores, `shapes-${this.run_id}`, `tabs-${size}`);
      const device = new BrowserReplica(
        browser.name,
        profile,
        browser.built,
        this.setting.url,
        size,
      );
      await device.before(POSTS);
      const tabs = new Tabs(device);
      const started = performance.now();
      await device.open(true);
      await device.idle();
      const opened = performance.now() - started;
      this.report(
        "tabs",
        "open them all",
        "embedded",
        size,
        "tab",
        [{ work: {}, ms: opened, by: {} }],
        size,
      );
      const base = `${this.run_id}:tabs:${size}`;
      await this.hosted.mutation(api.seed, { run: `${base}:all`, count: PAGE, bytes: BODY });
      for (let t = 0; t < size; t += 1)
        await this.hosted.mutation(api.seed, { run: `${base}:${t}`, count: PAGE, bytes: BODY });
      const on = device.pages.map((page) => ({
        watch: (
          reference: FunctionReference<"query">,
          args: Record<string, Value>,
          answered: (answer: unknown) => void,
        ) => device.watchOn(page, reference, args, answered),
      }));
      const shared = on.map((tab) =>
        this.held(tab, api.window, { run: `${base}:all`, lo: 0, hi: PAGE }),
      );
      const own = on.map((tab, t) =>
        this.held(tab, api.window, { run: `${base}:${t}`, lo: 0, hi: PAGE }),
      );
      await Promise.all(
        [...shared, ...own].map((held) => held.until((answer) => rowsOf(answer).length === PAGE)),
      );
      const change: Sample[] = [];
      for (let k = 0; k < 5; k += 1) {
        const body = this.body();
        change.push(
          await this.meter.take([tabs], async () => {
            await this.hosted.mutation(api.bump, { run: `${base}:all`, n: 3, body });
            await Promise.all(shared.map((held) => held.until(shows(3, body))));
          }),
        );
      }
      this.report("tabs", "one change, every tab holds it", "embedded", size, "change", change, 5);
      const one: Sample[] = [];
      for (let k = 0; k < 5; k += 1) {
        const body = this.body();
        one.push(
          await this.meter.take([tabs], async () => {
            await this.hosted.mutation(api.bump, { run: `${base}:0`, n: 3, body });
            await own[0]?.until(shows(3, body));
          }),
        );
      }
      this.report("tabs", "one change, one tab holds it", "embedded", size, "change", one, 5);
      const write: Sample[] = [];
      for (let k = 0; k < 5; k += 1) {
        const body = this.body();
        write.push(
          await this.meter.take([tabs], async () => {
            await device.mutation(api.bump, { run: `${base}:all`, n: 4, body });
            await Promise.all(shared.map((held) => held.until(shows(4, body))));
          }),
        );
      }
      this.report(
        "tabs",
        "last tab's write, every tab holds it",
        "embedded",
        size,
        "write",
        write,
        5,
      );
      await device.destroy();
    }
  }

  private table_text(): string {
    const groups = new Map<string, Result[]>();
    for (const result of this.results) {
      const key = `${result.shape} | ${result.op} | ${result.lane}`;
      groups.set(key, [...(groups.get(key) ?? []), result]);
    }
    const lines: string[] = [];
    for (const [key, rows] of groups) {
      const ordered = rows.sort((a, b) => a.size - b.size);
      lines.push(
        `${key} (per ${ordered[0]?.unit ?? "op"}; sizes ${ordered.map((row) => row.size).join(", ")})`,
      );
      for (const [name, label] of FIGURES) {
        const values = ordered.map((row) => (name === "ms" ? row.ms.mean : (row.mean[name] ?? 0)));
        if (values.every((value) => value === 0)) continue;
        const ratios = values
          .slice(1)
          .map((value, at) => (value / Math.max(values[at] ?? 1, 1e-9)).toFixed(2));
        lines.push(
          `  ${label.padEnd(26)} ${values.map((value) => Number(value.toPrecision(4))).join(" / ")}  x${ratios.join(" x")}`,
        );
      }
    }
    return lines.join("\n");
  }

  async run(): Promise<void> {
    const { out, guardMs } = this.setting;
    const guard = setTimeout(() => {
      console.error(`shapes: stalled past its guard at ${this.stage}`);
      process.exit(1);
    }, guardMs);
    const log = this.browser === undefined ? out : out?.slice(0, -this.browser.name.length - 1);
    this.meter = new Meter(new Marks(`${log}.backend.functions.jsonl`), this.hosted);
    const shapes: Record<string, () => Promise<void>> = {
      table: () => this.table(),
      depth: () => this.depth(),
      resident: () => this.resident(),
      answer: () => this.answer(),
      queries: () => this.queries(),
      pending: () => this.pending(),
      session: () => this.session(),
      store: () => this.stored(),
      fields: () => this.fields(),
      watchers: () => this.watchers(),
      clients: () => this.clients(),
      tabs: () => this.tabs(),
    };
    const every = Object.keys(shapes).filter((name) => name !== "tabs");
    const named =
      this.browser === undefined
        ? (process.env.EMBEDDED_SHAPES ?? every.join(",")).split(",")
        : ["tabs"];
    for (const name of named) {
      try {
        await shapes[name]?.();
      } catch (error) {
        this.failures.push(`${name} at ${this.stage}: ${String(error)}`);
        console.error(`shapes: ${name} at ${this.stage}: ${String(error)}`);
      }
      this.meter.deployment = true;
    }
    clearTimeout(guard);
    this.flush();
    console.log(this.table_text());
    process.exit(this.failures.length === 0 ? 0 : 1);
  }
}
