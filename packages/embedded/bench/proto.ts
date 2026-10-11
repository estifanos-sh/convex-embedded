import { type ChildProcessWithoutNullStreams, spawn } from "node:child_process";
import { mkdir, rm, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { createInterface } from "node:readline";

import { ConvexClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Wire } from "./linear/wire";

/**
 * Protocol v19's prototype (`crates/proto`, `src/sequence/proto`) against the private backend
 * `tool bench --venue backend` deployed the bench's application to. Each device is a process of
 * the Rust device (`crates/proto/examples/device.rs`), its store on disk, driven here over a
 * Convex client whose socket bytes are counted:
 *
 * - `proto-keystrokes`: one device types `operations` keystrokes at the end of a field, each
 *   awaited until the deployment committed it (its push latency), its feed subscribed.
 * - `proto-catch-up`: a device holding the field goes offline while another types `operations`
 *   keystrokes; timed from its return until its feed reached the head. A fresh device then installs
 *   a snapshot instead, timed apart.
 * - `proto-converge`: three devices type `operations` keystrokes each at random places at once;
 *   timed until every device's feed reached the head. Every device's view, canonical text and root
 *   must equal the deployment's.
 *
 * It writes `PREFIX.backend.NOTES.WORKLOAD.json` as `bench/replication.ts` does, with the wire's
 * bytes, the push latencies, the devices' counted heaps and the outcomes beside the row.
 */
const env = process.env;
const url = env.EMBEDDED_BENCH_URL;
const workload = env.EMBEDDED_LINEAR_PHASE;
const notes = Number(env.EMBEDDED_LINEAR_SCALES ?? 200);
const operations = Number(env.EMBEDDED_LINEAR_OPERATIONS ?? 200);
const out = env.EMBEDDED_LINEAR_OUT;
const stores = env.EMBEDDED_LINEAR_STORES ?? join(process.cwd(), "node_modules/.cache/replication");
const binary = env.EMBEDDED_PROTO_DEVICE;
if (url === undefined || workload === undefined || binary === undefined)
  throw new Error(
    "the proto bench needs EMBEDDED_BENCH_URL, EMBEDDED_LINEAR_PHASE and EMBEDDED_PROTO_DEVICE",
  );

const create = makeFunctionReference<"mutation">("proto:create");
const type = makeFunctionReference<"mutation">("proto:type");
const feed = makeFunctionReference<"query">("proto:feed");
const snapshot = makeFunctionReference<"query">("proto:snapshot");

const FEED_PAGE = 256;
const base64 = (bytes: ArrayBuffer): string => Buffer.from(bytes).toString("base64");
const buffer = (text: string): ArrayBuffer => new Uint8Array(Buffer.from(text, "base64")).buffer;

type Answer = Record<string, unknown>;

/** The Rust device process: one JSON command a line, answered in order. */
class Process {
  readonly #child: ChildProcessWithoutNullStreams;
  readonly #waiting: ((answer: Answer) => void)[] = [];

  constructor(path: string) {
    this.#child = spawn(path, [], { stdio: ["pipe", "pipe", "pipe"] });
    createInterface({ input: this.#child.stdout }).on("line", (line) => {
      this.#waiting.shift()?.(JSON.parse(line) as Answer);
    });
    this.#child.stderr.on("data", (data: Buffer) => process.stderr.write(data));
  }

  ask(command: Answer): Promise<Answer> {
    return new Promise((resolve, reject) => {
      this.#waiting.push((answer) =>
        answer.error === undefined
          ? resolve(answer)
          : reject(new Error(JSON.stringify(answer.error))),
      );
      this.#child.stdin.write(`${JSON.stringify(command)}\n`);
    });
  }

  close(): void {
    this.#child.stdin.end();
  }
}

interface Settled {
  readonly outcome: string;
  readonly seq: number;
}

/** A device online: its process, its Convex client and its feed subscription. */
class Device {
  seq = 0;
  len = 0;
  readonly outcomes = new Map<string, number>();
  snapshots = 0;
  #writer = new ArrayBuffer(0);
  #process: Process | undefined;
  #client: ConvexClient | undefined;
  #stop: (() => void) | undefined;
  #applying = Promise.resolve();
  #waiters: { seq: number; resolve: () => void }[] = [];

  constructor(
    readonly dir: string,
    readonly replica: string,
    readonly field: string,
    readonly wire: Wire,
  ) {}

  get #device(): Process {
    if (this.#process === undefined) throw new Error("proto device: not open");
    return this.#process;
  }

  async open(): Promise<void> {
    await mkdir(this.dir, { recursive: true });
    this.#process = new Process(binary!);
    const opened = await this.#device.ask({
      op: "open",
      dir: this.dir,
      deployment: url,
      replica: this.replica,
    });
    this.#writer = buffer(String(opened.writer));
    this.seq = Number(opened.seq);
    this.#client = new ConvexClient(url!, { webSocketConstructor: this.wire.socket });
    this.#subscribe();
  }

  #subscribe(): void {
    this.#stop?.();
    const after = this.seq;
    this.#stop = this.#client!.onUpdate(
      feed,
      { field: this.field, after, limit: FEED_PAGE },
      (answer) => {
        const page = answer as { entries: ArrayBuffer[]; seq: number };
        if (page.entries.length === 0) return;
        this.#applying = this.#applying.then(() => this.#answer(page.entries));
      },
    );
  }

  async #answer(entries: ArrayBuffer[]): Promise<void> {
    const answered = await this.#device.ask({ op: "answer", entries: entries.map(base64) });
    if (answered.ok === true) {
      const seq = Number(answered.seq);
      if (seq > this.seq) {
        this.seq = seq;
        this.#subscribe();
      }
    } else if (answered.gap === true) {
      await this.install();
    } else {
      throw new Error(`proto device ${this.replica}: ${String(answered.error)}`);
    }
    this.#waiters = this.#waiters.filter((waiter) => {
      if (this.seq < waiter.seq) return true;
      waiter.resolve();
      return false;
    });
  }

  /** Install the head's visible state, then follow the feed from it. */
  async install(): Promise<void> {
    const head = (await this.#client!.query(snapshot, { field: this.field })) as {
      seq: number;
      runs: ArrayBuffer;
      root: ArrayBuffer;
    };
    await this.#device.ask({
      op: "snapshot",
      seq: head.seq,
      runs: base64(head.runs),
      root: base64(head.root),
    });
    this.snapshots += 1;
    this.seq = head.seq;
    this.#subscribe();
  }

  /** Resolves once the feed has brought this device to `seq`. */
  reach(seq: number): Promise<void> {
    if (this.seq >= seq) return Promise.resolve();
    return new Promise((resolve) => this.#waiters.push({ seq, resolve }));
  }

  /** The handler's keystroke: author the record, push it, and settle it by the deployment's answer. */
  async type(pos: number, remove: number, text: string): Promise<Settled> {
    const authored = await this.#device.ask({ op: "edit", pos, remove, text });
    this.len = Number(authored.len);
    const settled = (await this.#client!.mutation(type, {
      field: this.field,
      writer: this.#writer,
      base: Number(authored.base),
      record: buffer(String(authored.record)),
      pos,
      remove,
      text,
    })) as Settled;
    this.outcomes.set(settled.outcome, (this.outcomes.get(settled.outcome) ?? 0) + 1);
    await this.#device.ask({
      op: "settle",
      counter: Number(authored.counter),
      merged: settled.outcome !== "head",
    });
    return settled;
  }

  state(): Promise<Answer> {
    return this.#device.ask({ op: "state" });
  }

  async close(): Promise<void> {
    await this.#applying;
    this.#stop?.();
    await this.#client?.close();
    this.#process?.close();
    this.#process = undefined;
  }
}

const run = crypto.randomUUID().slice(0, 8);
const field = `proto-${workload}-${run}`;
const root = join(stores, `proto-${run}`);
const admin = new ConvexClient(url);
await admin.mutation(create, { field });
const head = async () =>
  (await admin.query(snapshot, { field })) as { seq: number; runs: ArrayBuffer; root: ArrayBuffer };

const wire = new Wire();
const latencies: number[] = [];
const extra: Record<string, unknown> = {};
let started = 0;
let expected = operations;
const begin = () => {
  wire.clear();
  started = performance.now();
};
const epoch = (at: number) => (performance.timeOrigin + at) / 1000;
const devices: Device[] = [];

if (workload === "proto-keystrokes") {
  const device = new Device(join(root, "a"), `a-${run}`, field, wire);
  devices.push(device);
  await device.open();
  begin();
  for (let at = 0; at < operations; at += 1) {
    const sent = performance.now();
    await device.type(device.len, 0, "d");
    latencies.push(performance.now() - sent);
  }
  await device.reach((await head()).seq);
} else if (workload === "proto-catch-up") {
  const writer = new Device(join(root, "a"), `a-${run}`, field, new Wire());
  const reader = new Device(join(root, "b"), `b-${run}`, field, wire);
  devices.push(writer, reader);
  await writer.open();
  await reader.open();
  await reader.close();
  for (let at = 0; at < operations; at += 1) await writer.type(writer.len, 0, "d");
  const target = (await head()).seq;
  begin();
  await reader.open();
  await reader.reach(target);
  const caught = performance.now();
  const fresh = new Device(join(root, "c"), `c-${run}`, field, new Wire());
  devices.push(fresh);
  await fresh.open();
  const installing = performance.now();
  await fresh.install();
  await fresh.reach(target);
  extra.snapshotMs = performance.now() - installing;
  extra.snapshotBytes = (await head()).runs.byteLength;
  extra.feedMs = caught - started;
} else if (workload === "proto-converge") {
  for (const name of ["a", "b", "c"]) {
    const device = new Device(join(root, name), `${name}-${run}`, field, wire);
    devices.push(device);
    await device.open();
  }
  begin();
  let seed = 7;
  const random = (bound: number) => {
    seed = (seed * 1103515245 + 12345) % 2147483648;
    return bound <= 0 ? 0 : seed % (bound + 1);
  };
  await Promise.all(
    devices.map(async (device, index) => {
      for (let at = 0; at < operations; at += 1) {
        const pos = random(device.len);
        const remove = at % 7 === 6 && pos < device.len ? 1 : 0;
        await device.type(pos, remove, "abc"[index] ?? "x");
      }
    }),
  );
  const target = (await head()).seq;
  await Promise.all(devices.map((device) => device.reach(target)));
  expected = operations * devices.length;
} else {
  throw new Error(
    `unknown proto workload ${workload}; one of proto-keystrokes, proto-catch-up, proto-converge`,
  );
}
const ended = performance.now();
const ms = ended - started;

const final = await head();
const deployed = Buffer.from(final.root).toString("base64");
const states = await Promise.all(devices.map((device) => device.state()));
const checks = states.map((state, index) => ({
  device: devices[index]!.replica,
  seq: state.seq,
  rootMatches: state.root === deployed,
  viewMatchesCanonical: state.text === state.canonical,
  pending: state.pending,
  divergences: state.divergences,
  live: state.live,
  peak: state.peak,
}));
const outcomes: Record<string, number> = {};
for (const device of devices)
  for (const [outcome, count] of device.outcomes)
    outcomes[outcome] = (outcomes[outcome] ?? 0) + count;
for (const device of devices) await device.close();
await admin.close();
await rm(root, { recursive: true, force: true });

const row: Row = {
  browser: "node",
  scale: notes,
  subject: "proto",
  workload,
  phase: "once",
  ops: expected,
  ms,
  io: undefined,
  memory: { process: Footprint.read() },
};
const sorted = [...latencies].sort((a, b) => a - b);
const quantile = (q: number) => sorted[Math.min(sorted.length - 1, Math.floor(q * sorted.length))];
const report = {
  browser: "node",
  rows: [row],
  timed: [epoch(started), epoch(ended)],
  wire: { sent: wire.sent, received: wire.received },
  ...(sorted.length === 0 ? {} : { latency: { p50: quantile(0.5), p90: quantile(0.9) } }),
  seq: final.seq,
  outcomes,
  devices: checks,
  ...extra,
};
if (out !== undefined) {
  const path = `${out}.backend.${notes}.${workload}.json`;
  await mkdir(dirname(path), { recursive: true });
  await writeFile(path, JSON.stringify(report, null, 2));
}
console.info(
  `proto bench ${workload}: ${ms.toFixed(1)} ms over ${expected} edits ${JSON.stringify({ outcomes, checks })}`,
);
const converged = checks.every(
  (check) => check.rootMatches && check.viewMatchesCanonical && check.pending === 0,
);
if (!converged) {
  console.error(`proto bench ${workload}: devices parted from the deployment`);
  process.exitCode = 1;
}
