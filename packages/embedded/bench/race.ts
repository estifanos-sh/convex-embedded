import { test } from "vitest";
import { commands } from "vitest/browser";

import { Linear, type Dataset, type Plan } from "./linear/data";
import { EngineSubject } from "./linear/engine";
import { FloorSubject } from "./linear/floor";
import { IdbSubject } from "./linear/idb";
import { Race, sequence, type Sizes } from "./linear/measure";
import type { Memory } from "./linear/probe";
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
  readonly sizes: Sizes;
};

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
const config = __LINEAR_BENCH__;
const run = crypto.randomUUID().slice(0, 8);
const race = new Race(
  {
    name: config.browser,
    trace: config.trace,
    workloads: config.workloads,
    traceStart: (path) => commands.linearTraceStart(path),
    traceStop: () => commands.linearTraceStop(),
    memory: measured,
    usage,
  },
  config.batch,
  config.sizes,
);

test(
  "Linear-shaped workloads on the embedded store, IndexedDB, Turso, and the raw OPFS floor",
  async () => {
    for (const scale of config.scales) {
      const dataset = Linear.dataset(scale, SEED);
      const plan = Linear.plan(dataset, config.operations);
      for (const name of config.subjects) {
        const subject = subjectNamed(name, scale);
        try {
          await race.measure(subject, dataset, plan, scale);
          if (subject instanceof IdbSubject && race.wanted("write")) {
            await durabilities(dataset, plan, scale);
          }
        } finally {
          await subject.destroy();
        }
      }
    }
    const report = JSON.stringify(
      { browser: config.browser, seed: SEED, rows: race.rows },
      null,
      2,
    );
    if (config.out !== null) {
      await commands.linearReportWrite(`${config.out}.${config.browser}.json`, report);
    }
    console.info(`linear bench ${config.browser}\n${race.table()}`);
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

/** IndexedDB's writes again under each durability it offers. */
async function durabilities(dataset: Dataset, plan: Plan, scale: number): Promise<void> {
  for (const durability of ["strict", "relaxed"] as const) {
    const variant = new IdbSubject(`linear-${scale}-${run}`, durability);
    variant.keys(dataset);
    await variant.open();
    const started = performance.now();
    await sequence(plan.writes, (p, index) => variant.update(p, index % 5, Date.now()));
    race.rows.push({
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
