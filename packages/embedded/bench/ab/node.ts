import { execFileSync } from "node:child_process";
import { readdirSync } from "node:fs";
import { mkdir, rm, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { makeFunctionReference } from "convex/server";
import { embeddedSchema } from "virtual:convex-embedded";

import { tables } from "../../src/runtime/tables";
import { Value } from "../../src/runtime/value";
import { Allocations } from "../linear/allocations";
import { HeapCounter } from "../linear/counter";
import { Linear } from "../linear/data";
import { MainThread } from "../linear/thread";
import { Threaded } from "../linear/threaded";
import { CASES } from "./cases";
import type { Host } from "./host";
import { type Case, type Counter, type Counts, type Pair, Pairs, type Paired } from "./pairs";
import { Table } from "./table";

/** The rows one load transaction carries, as the Linear race's load batches them. */
const BATCH = 500;
const SEED = 20260924;

/** What a build's open holds: its resident bytes and its threads, with the store open and after. */
interface Footprint {
  readonly rss: number;
  readonly threads: number;
}

/** This process's resident bytes and its thread count. */
function footprint(): Footprint {
  const threads =
    process.platform === "linux"
      ? readdirSync("/proc/self/task").length
      : execFileSync("ps", ["-M", "-p", String(process.pid)], { encoding: "utf8" })
          .trim()
          .split("\n").length - 1;
  return { rss: process.memoryUsage().rss, threads };
}

/**
 * The JavaScript heap's held bytes and a full collection, where the process exposes collection
 * (`--expose-gc`): what a side leaves on the heap is read between them.
 */
function heap(): { held?: () => number; collect?: () => void } {
  const collect: unknown = Reflect.get(globalThis, "gc");
  if (typeof collect !== "function") return {};
  const v8 = process.getBuiltinModule("v8");
  return {
    held: () => v8.getHeapStatistics().used_heap_size,
    collect: () => {
      Reflect.apply(collect, globalThis, []);
    },
  };
}

/**
 * The A/B harness in a Node or Bun process: the bench application's client, its store on a
 * thread of its own over the addon `CONVEX_EMBEDDED_NATIVE` names, as the Node client runs one.
 * `open` takes the addon's path for the revisions this build races, whose own harness opens it.
 */
export class NodeAb {
  private constructor(
    readonly host: Host,
    readonly cases: readonly Case<Host>[],
    private readonly device: Threaded,
    private readonly dir: string,
  ) {}

  static async open(name: string, addon: string, dir: string, items: number): Promise<NodeAb> {
    await mkdir(dir, { recursive: true });
    const device = new Threaded(
      join(dir, "ab.db"),
      undefined,
      {},
      { entry: new URL("device-worker.mjs", import.meta.url), addon },
    );
    const { client } = device;
    await client.open();
    const host: Host = {
      name,
      calls: {
        mutation: (call, args) => client.mutation(makeFunctionReference<"mutation">(call), args),
        query: (call, args) => client.query(makeFunctionReference<"query">(call), args),
        watch: (call, args, onUpdate = () => undefined) => {
          const watch = client.watchQuery(makeFunctionReference<"query">(call), args);
          return watch.onUpdate(() => onUpdate(watch.localQueryResult()));
        },
      },
      read: (table, id) => device.read(table, id),
      schema: tables(embeddedSchema.runtimeStoreSchema),
      meter: { now: () => performance.now(), ...heap() },
      items,
    };
    return new NodeAb(host, CASES, device, dir);
  }

  /**
   * Each case `theirs`, another revision's build of this module, holds too, as a pair of the two
   * builds' own operations: theirs as `a`, ours as `b`, so one process compares the revisions
   * operation by operation, each over a store of its own build.
   */
  against(
    theirs: NodeAb,
    counts?: { a: () => Counts | Promise<Counts>; b: () => Counts | Promise<Counts> },
  ): Case<Host>[] {
    const named = new Map(theirs.cases.map((test) => [test.name, test]));
    return this.cases.flatMap((test) => {
      const their = named.get(test.name) ?? test;
      if (test.local === true) return [];
      return [
        {
          name: `${test.name} [against]`,
          workload: test.workload,
          open: async (): Promise<Pair> => {
            const before = await their.open(theirs.host);
            const after = await test.open(this.host);
            return {
              a: before.a,
              b: after.a,
              // The two builds answer each operation alike, or the race says nothing of the move.
              same: (a, b) => Value.equal(a, b),
              ...(counts === undefined ? {} : { counts }),
              close: async () => {
                await before.close?.();
                await after.close?.();
              },
            };
          },
        },
      ];
    });
  }

  /** Throws unless this build's store thread loaded `addon`, as a build that cannot say did not. */
  async verify(addon: string): Promise<void> {
    const loaded = await this.device.loaded();
    if (loaded !== addon)
      throw new Error(`a build loaded ${loaded ?? "an addon it cannot name"}, not ${addon}`);
  }

  /** The store calls this build's store thread has made, and its addon's allocated bytes. */
  calls(): Promise<Counts> {
    return this.device.calls();
  }

  /**
   * The counters of this build's side: the main thread's and the store thread's JavaScript
   * allocations, the addon's where it counts them, and the messages and bytes that cross between
   * the threads.
   */
  counter(main: Allocations, native: HeapCounter | undefined): Counter {
    const { device } = this;
    let from = { main: 0, worker: 0, native: 0 };
    let read: Record<string, number> = {};
    return {
      start: async () => {
        read = await device.reads().catch(() => ({}));
        from = {
          main: main.read(),
          worker: await device.allocations(),
          native: native?.read().allocated ?? 0,
        };
        await device.count(true);
      },
      stop: async () => {
        const crossed = await device.count(false);
        const measured = {
          "main B": main.read() - from.main,
          "worker B": (await device.allocations()) - from.worker,
          ...(native === undefined ? {} : { "native B": native.read().allocated - from.native }),
        };
        const after = await device.reads().catch(() => ({}));
        const counted = Object.fromEntries(
          Object.entries(after).map(([name, value]) => [`core ${name}`, value - (read[name] ?? 0)]),
        );
        return { ...counted, ...measured, crossings: crossed.messages, "crossed B": crossed.bytes };
      },
    };
  }

  async close(): Promise<void> {
    await this.device.close();
    await rm(this.dir, { recursive: true, force: true });
  }
}

/** A build's counters where everything runs on the main thread: its allocations, and its addon's. */
function inProcess(main: Allocations, native: HeapCounter | undefined): Counter {
  let from = { main: 0, native: 0 };
  return {
    start: async () => {
      from = { main: main.read(), native: native?.read().allocated ?? 0 };
    },
    stop: async () => ({
      "main B": main.read() - from.main,
      ...(native === undefined ? {} : { "native B": native.read().allocated - from.native }),
    }),
  };
}

/**
 * The load of 10,000 issues as the Linear race loads them, a transaction of `BATCH` rows each
 * operation, cycling through the dataset; a counted pass of its twenty batches is the load.
 */
function load(host: Host): () => Promise<unknown> {
  const { issues } = Linear.dataset(10_000, SEED);
  let at = 0;
  return () => {
    const rows = issues.slice(at, at + BATCH);
    at = (at + BATCH) % issues.length;
    return host.calls.mutation("local/linear:insertIssues", { rows });
  };
}

/**
 * `run.ts --race ab --host node|bun`: each case's pair interleaved over one store, written to
 * `EMBEDDED_AB_OUT`. With `EMBEDDED_AB_AGAINST` (another revision's build of this module and its
 * addon, `MODULE|ADDON`), each case's own operation runs on both builds instead.
 */
async function main(): Promise<void> {
  const env = process.env;
  const runtime = process.versions.bun === undefined ? "node" : "bun";
  const stores = env.EMBEDDED_AB_STORES ?? join(process.cwd(), "node_modules/.cache/ab-node");
  const only = env.EMBEDDED_AB_CASES?.split(",");
  const items = Number(env.EMBEDDED_LINEAR_ITEMS ?? 4096);
  const addon = env.CONVEX_EMBEDDED_NATIVE;
  if (addon === undefined) throw new Error("CONVEX_EMBEDDED_NATIVE names no addon");
  /** Whether both builds' addons count their heaps (`--heap`). */
  const counting = env.EMBEDDED_LINEAR_HEAP === "1";
  const main = new Allocations();
  const [module, other] = env.EMBEDDED_AB_AGAINST?.split("|") ?? [];
  const opened: Record<string, { before: Footprint; open: Footprint; after: Footprint }> = {};
  /** Opens a build's harness, reading the process's footprint before, while open, and after. */
  const measured = async <T extends { close(): Promise<void> }>(
    name: string,
    open: (dir: string) => Promise<T>,
  ): Promise<void> => {
    const before = footprint();
    const harness = await open(join(stores, `footprint-${name}`));
    const held = footprint();
    await harness.close();
    opened[name] = { before, open: held, after: footprint() };
  };
  const built: { NodeAb: typeof NodeAb } | undefined =
    module === undefined ? undefined : await import(module);
  if (built !== undefined && other !== undefined)
    await measured("theirs", (dir) => built.NodeAb.open(runtime, other, dir, items));
  await measured("ours", (dir) => NodeAb.open(runtime, addon, dir, items));
  const ours = await NodeAb.open(runtime, addon, join(stores, "ours"), items);
  const theirs =
    built === undefined || other === undefined
      ? undefined
      : await built.NodeAb.open(runtime, other, join(stores, "theirs"), items);
  await ours.verify(addon);
  if (theirs !== undefined && other !== undefined) await theirs.verify(other);
  const ourHeap = counting ? HeapCounter.open(addon) : undefined;
  const theirHeap = counting && other !== undefined ? HeapCounter.open(other) : undefined;
  const ourCounter = peaked(ours.counter(main, ourHeap), ourHeap);
  const theirCounter =
    theirs === undefined ? undefined : peaked(theirs.counter(main, theirHeap), theirHeap);
  const rows: Paired[] = [];
  try {
    const meter = { now: () => performance.now(), thread: () => MainThread.open(), ...heap() };
    const pairs = new Pairs(meter, Number(env.EMBEDDED_AB_ROUNDS ?? 300));
    const calls =
      theirs === undefined ? undefined : { a: () => theirs.calls(), b: () => ours.calls() };
    const cases =
      theirs === undefined ||
      built === undefined ||
      other === undefined ||
      theirCounter === undefined
        ? ours.cases.map((test) => counted(test, ourCounter, ourCounter))
        : [
            ...ours.against(theirs, calls).map((test) => counted(test, theirCounter, ourCounter)),
            counted(
              {
                name: "load 10k [against]",
                workload: "load",
                counted: 10_000 / BATCH,
                open: async () => ({
                  a: load(theirs.host),
                  b: load(ours.host),
                  ...(calls === undefined ? {} : { counts: calls }),
                }),
              },
              theirCounter,
              ourCounter,
            ),
            counted(
              {
                name: "cold open [against]",
                workload: "open",
                counted: 10,
                open: async () => {
                  let n = 0;
                  const cold =
                    <T extends { close(): Promise<void> }>(open: (dir: string) => Promise<T>) =>
                    async () => {
                      const harness = await open(join(stores, `cold-${n++}`));
                      await harness.close();
                    };
                  return {
                    a: cold((dir) => built.NodeAb.open(runtime, other, dir, items)),
                    b: cold((dir) => NodeAb.open(runtime, addon, dir, items)),
                  };
                },
              },
              peaked(inProcess(main, theirHeap), theirHeap),
              peaked(inProcess(main, ourHeap), ourHeap),
            ),
          ];
    for (const test of cases) {
      if (only !== undefined && !only.some((name) => test.name.startsWith(name))) continue;
      const row = await pairs.run(runtime, test, ours.host);
      rows.push(row);
      console.log(Table.line(row));
    }
    for (const [name, held] of Object.entries(opened))
      console.log(
        `${runtime}  open footprint ${name}: threads ${held.before.threads}→${held.open.threads}→${held.after.threads}, rss ${(held.before.rss / 2 ** 20).toFixed(1)}→${(held.open.rss / 2 ** 20).toFixed(1)}→${(held.after.rss / 2 ** 20).toFixed(1)} MiB, maxRSS ${(process.resourceUsage().maxRSS / 1024).toFixed(1)} MiB`,
      );
  } finally {
    await theirs?.close();
    await ours.close();
  }
  if (env.EMBEDDED_AB_OUT !== undefined) {
    await mkdir(dirname(env.EMBEDDED_AB_OUT), { recursive: true });
    await writeFile(env.EMBEDDED_AB_OUT, JSON.stringify({ host: runtime, rows, opened }, null, 2));
  }
  const failed = rows.filter((row) => row.error !== undefined);
  if (failed.length > 0)
    throw new Error(`A/B cases failed: ${failed.map((row) => row.case).join(", ")}`);
}

/** `test` with each side counted by its build's counter. */
/**
 * `counter` with its addon's high-water above the bytes live as each counted half starts: the
 * most the half's operations held at once beside what was already live, which `Pairs` keeps the
 * greatest of rather than dividing over the operations.
 */
function peaked(counter: Counter, native: HeapCounter | undefined): Counter {
  if (native === undefined) return counter;
  let live = 0;
  return {
    start: async () => {
      native.start();
      live = native.read().live;
      await counter.start();
    },
    stop: async () => ({ ...(await counter.stop()), "native peak B": native.read().peak - live }),
  };
}

function counted(test: Case<Host>, a: Counter, b: Counter): Case<Host> {
  return {
    ...test,
    open: async (host) => {
      const pair = await test.open(host);
      return { ...pair, counted: { a, b } };
    },
  };
}

if (import.meta.main) await main();
