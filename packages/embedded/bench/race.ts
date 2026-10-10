import { test } from "vitest";
import { commands } from "vitest/browser";

import { Linear, type Dataset, type Plan } from "./linear/data";
import { EngineSubject } from "./linear/engine";
import { FloorSubject } from "./linear/floor";
import { IdbSubject } from "./linear/idb";
import type { IoCount, Memory } from "./linear/probe";
import { StoreSubject } from "./linear/store";
import { TursoSubject } from "./linear/turso";
import type { Subject } from "./linear/subject";

declare module "vitest/browser" {
  interface BrowserCommands {
    linearTraceStart(path: string): Promise<boolean>;
    linearTraceStop(): Promise<void>;
    linearReportWrite(path: string, text: string): Promise<void>;
  }
}

declare const __LINEAR_BENCH__: {
  readonly browser: string;
  readonly scales: readonly number[];
  readonly operations: number;
  readonly batch: number;
  readonly subjects: readonly string[];
  readonly out: string | null;
  /** A directory to write one Chromium trace per measured workload into; timings then skew. */
  readonly trace: string | null;
  /** The workloads to measure beside `load`, which runs untraced unless named; all when null. */
  readonly workloads: readonly string[] | null;
};

interface Row {
  browser: string;
  scale: number;
  subject: string;
  workload: string;
  /**
   * `cold` runs first in a fresh worker and pays compiling the code it reaches; `cold-excl-compile`
   * runs after a warm-up query of another shape that reads none of its blocks, so its code is
   * compiled and none of its data cached.
   */
  phase: "cold" | "cold-excl-compile" | "warm" | "once";
  ops: number;
  ms: number;
  io: IoCount | undefined;
  /** What the workload left in memory, where it can be read; reported, never gated. */
  memory: Memory | undefined;
}

/** Chromium's measurement of the page's agent cluster, its workers included. */
interface MemoryMeasurement {
  bytes: number;
}

declare global {
  interface Performance {
    measureUserAgentSpecificMemory?(): Promise<MemoryMeasurement>;
  }
}

const SEED = 20260924;
const LIMIT = 50;
const config = __LINEAR_BENCH__;
const rows: Row[] = [];
const run = crypto.randomUUID().slice(0, 8);

test(
  "Linear-shaped workloads on the embedded store, IndexedDB, Turso, and the raw OPFS floor",
  async () => {
    for (const scale of config.scales) {
      const dataset = Linear.dataset(scale, SEED);
      const plan = Linear.plan(dataset, config.operations);
      for (const name of config.subjects) {
        const subject = subjectNamed(name, scale);
        try {
          await measureSubject(subject, dataset, plan, scale);
        } finally {
          await subject.destroy();
        }
      }
    }
    const report = JSON.stringify({ browser: config.browser, seed: SEED, rows }, null, 2);
    if (config.out !== null) {
      await commands.linearReportWrite(`${config.out}.${config.browser}.json`, report);
    }
    console.info(`linear bench ${config.browser}\n${table(rows)}`);
  },
  6 * 60 * 60 * 1000,
);

function subjectNamed(name: string, scale: number): Subject {
  const id = `linear-${scale}-${run}`;
  switch (name) {
    case "embedded":
      return new StoreSubject(id, "shipped");
    case "embedded-dev":
      return new StoreSubject(id, "dev");
    case "embedded-heap":
      return new StoreSubject(id, "heap");
    case "indexeddb":
      return new IdbSubject(id, "default");
    case "opfs-floor":
      return new FloorSubject(id);
    case "lsm-engine":
      return new EngineSubject(id);
    case "turso":
      return new TursoSubject(id);
    default:
      throw new Error(`unknown bench subject ${name}`);
  }
}

async function measureSubject(
  subject: Subject,
  dataset: Dataset,
  plan: Plan,
  scale: number,
): Promise<void> {
  const record = async (
    workload: string,
    phase: Row["phase"],
    ops: number,
    work: () => Promise<unknown>,
  ): Promise<void> => {
    await subject.io();
    const traced =
      config.trace !== null &&
      (config.workloads === null || config.workloads.includes(workload)) &&
      (await commands.linearTraceStart(
        `${config.trace}/${config.browser}-${scale}-${subject.name}-${workload}-${phase}.json`,
      ));
    const started = performance.now();
    await work();
    const ms = performance.now() - started;
    if (traced) await commands.linearTraceStop();
    const memory = await measured(subject);
    rows.push({
      browser: config.browser,
      scale,
      subject: subject.name,
      workload,
      phase,
      ops,
      ms,
      io: await subject.io(),
      memory,
    });
    console.info(subject.name, scale, workload, phase, `${ms.toFixed(1)} ms`);
  };
  const size = await usage();
  await subject.open();
  const total =
    dataset.issues.length +
    dataset.labels.length +
    dataset.issueLabels.length +
    dataset.comments.length;
  await record("load", "once", total, () => subject.load(dataset, config.batch));
  await subject.close();
  rows.push({
    browser: config.browser,
    scale,
    subject: subject.name,
    workload: "stored-bytes",
    phase: "once",
    ops: 0,
    ms: (await subject.size()) ?? (await usage()) - size,
    io: undefined,
    memory: undefined,
  });
  const [team, state] = plan.lists[0]!;
  const workloads: [string, number, () => Promise<unknown>][] = [
    ["first-list", 1, () => subject.list(team, state, LIMIT)],
    ["hydrate", dataset.issues.length, () => subject.hydrate()],
    ["list", plan.lists.length, () => sequence(plan.lists, ([t, s]) => subject.list(t, s, LIMIT))],
    ["filter", plan.filters.length, () => sequence(plan.filters, (l) => subject.byLabel(l, LIMIT))],
    ["point", plan.points.length, () => sequence(plan.points, (p) => subject.get(p))],
    ["detail", plan.details.length, () => sequence(plan.details, (p) => subject.detail(p))],
  ];
  for (const [workload, ops, work] of workloads) {
    if (!wanted(workload)) continue;
    await record("open", "cold", 1, () => subject.open());
    await record(workload, "cold", ops, work);
    await record(workload, "warm", ops, work);
    await subject.close();
  }
  if (wanted("first-list")) {
    await subject.open();
    await subject.detail(warmup(dataset, team));
    await record("first-list", "cold-excl-compile", 1, () => subject.list(team, state, LIMIT));
    await subject.close();
  }
  if (!wanted("write")) return;
  await subject.open();
  await record("write", "once", plan.writes.length, () =>
    sequence(plan.writes, (p, index) => subject.update(p, index % 5, Date.now())),
  );
  await subject.close();
  if (subject instanceof IdbSubject) {
    for (const durability of ["strict", "relaxed"] as const) {
      const variant = new IdbSubject(`linear-${scale}-${run}`, durability);
      variant.keys(dataset);
      await variant.open();
      const started = performance.now();
      await sequence(plan.writes, (p, index) => variant.update(p, index % 5, Date.now()));
      rows.push({
        browser: config.browser,
        scale,
        subject: variant.name,
        workload: "write",
        phase: "once",
        ops: plan.writes.length,
        ms: performance.now() - started,
        io: undefined,
        memory: undefined,
      });
      await variant.close();
    }
  }
}

/**
 * The issue whose detail compiles the first list's code: the last one outside the list's team, so
 * its row, labels and comments share no block with the list's index range or its rows.
 */
function warmup(dataset: Dataset, team: string): number {
  return dataset.issues.findLastIndex((issue) => issue.team !== team);
}

function wanted(workload: string): boolean {
  return config.workloads === null || config.workloads.includes(workload);
}

async function sequence<T>(
  items: readonly T[],
  work: (item: T, index: number) => Promise<unknown>,
): Promise<void> {
  for (const [index, item] of items.entries()) await work(item, index);
}

/**
 * The subject's memory after a workload, with the page's where Chromium measures it: only a
 * cross-origin isolated page can, and the bench launches Chromium to measure at once rather than
 * at its next collection.
 */
async function measured(subject: Subject): Promise<Memory | undefined> {
  const memory = await subject.memory();
  if (!crossOriginIsolated || performance.measureUserAgentSpecificMemory === undefined) {
    return memory;
  }
  const { bytes } = await performance.measureUserAgentSpecificMemory();
  return { ...memory, jsBytes: bytes };
}

async function usage(): Promise<number> {
  return (await navigator.storage.estimate()).usage ?? 0;
}

function table(report: readonly Row[]): string {
  return report
    .map((row) =>
      [
        row.scale,
        row.subject.padEnd(18),
        row.workload.padEnd(12),
        row.phase.padEnd(5),
        String(row.ops).padStart(7),
        row.workload === "stored-bytes"
          ? `${(row.ms / 1024 / 1024).toFixed(1)} MiB`.padStart(12)
          : `${row.ms.toFixed(1)} ms`.padStart(12),
        row.io === undefined
          ? ""
          : `r ${row.io.reads}/${(row.io.readBytes / 1024).toFixed(0)}KiB/${row.io.readMs.toFixed(0)}ms w ${row.io.writes}/${(row.io.writeBytes / 1024).toFixed(0)}KiB/${row.io.writeMs.toFixed(0)}ms f ${row.io.flushes}/${row.io.flushMs.toFixed(0)}ms${row.io.wasmMs > 0 ? ` wasm ${row.io.wasmMs.toFixed(0)}ms` : ""}`,
        memoryText(row.memory),
      ].join("  "),
    )
    .join("\n");
}

function memoryText(memory: Memory | undefined): string {
  if (memory === undefined) return "";
  const mib = (bytes: number) => `${(bytes / 1024 / 1024).toFixed(1)}MiB`;
  return [
    memory.wasmBytes === undefined ? "" : `wasm ${mib(memory.wasmBytes)}`,
    memory.heap === undefined
      ? ""
      : `heap peak ${mib(memory.heap.peak)} live ${mib(memory.heap.live)} blocks ${memory.heap.blocks}`,
    memory.jsBytes === undefined ? "" : `js ${mib(memory.jsBytes)}`,
  ]
    .filter((part) => part !== "")
    .join(" ");
}
