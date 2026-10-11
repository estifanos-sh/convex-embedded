import { test } from "vitest";
import { commands } from "vitest/browser";

import { Linear } from "./linear/data";
import { Race, type Sizes } from "./linear/measure";
import { PageMemories } from "./linear/memories";
import type { Memory } from "./linear/probe";
import type { Subject } from "./linear/subject";
import { MainThread } from "./linear/thread";

declare module "vitest/browser" {
  interface BrowserCommands {
    linearTraceStart(path: string): Promise<boolean>;
    linearTraceStop(): Promise<void>;
    linearReportWrite(path: string, text: string): Promise<void>;
    linearMemory(): Promise<number | null>;
    linearBrowser(): Promise<string>;
  }
}

declare const __LINEAR_BENCH__: {
  readonly browser: string;
  readonly scales: readonly number[];
  readonly operations: number;
  readonly batch: number;
  readonly subjects: readonly string[];
  /** The report this run writes, `PATH.json`; none when null. */
  readonly out: string | null;
  /** A directory to write one Chromium trace per measured workload into; timings then skew. */
  readonly trace: string | null;
  readonly workloads: readonly string[] | null;
  readonly sizes: Sizes;
  /**
   * `run` opens each subject cold in this fresh profile, loads it and runs the workloads;
   * `restart` opens, in a new browser process, the store a `run` of the same `id` left.
   */
  readonly mode: "run" | "restart";
  readonly id: string;
};

/** Each subject's module: the race's production build of it, or the dev server's for the dev row. */
const ENTRIES: Record<string, string> = {
  embedded: "/linear-shipped/embedded.js",
  "embedded-heap": "/linear-shipped-heap/embedded.js",
  turso: "/linear-shipped/turso.js",
  indexeddb: "/linear-shipped/indexeddb.js",
  "lsm-engine": "/linear-shipped/lsm-engine.js",
  "hand-oracle": "/linear-shipped/hand-oracle.js",
};

const SEED = 20260924;
const config = __LINEAR_BENCH__;
// Kept before any subject's module loads, so a main-thread engine's memory is seen.
const pages = new PageMemories();
let baseline: number | undefined;
const race = new Race(
  {
    name: config.browser,
    trace: config.trace,
    workloads: config.workloads,
    traceStart: (path) => commands.linearTraceStart(path),
    traceStop: () => commands.linearTraceStop(),
    memory: measured,
    usage,
    thread: () => MainThread.open(),
  },
  config.batch,
  config.sizes,
);

test(
  "Linear-shaped workloads, each subject in a browser process and profile of its own",
  async () => {
    baseline = (await commands.linearMemory()) ?? undefined;
    for (const scale of config.scales) {
      const dataset = Linear.dataset(scale, SEED);
      const plan = Linear.plan(dataset, config.operations);
      for (const name of config.subjects) {
        const start = () => subjectNamed(name, `linear-${scale}-${config.id}`);
        if (config.mode === "restart") {
          const subject = await race.startup("storage-cold", scale, dataset, plan, start);
          await subject.destroy();
          continue;
        }
        const subject = await race.startup("cold", scale, dataset, plan, start);
        await race.load(subject, dataset, scale, true);
        for (const workload of Race.WORKLOADS) {
          if (race.wanted(workload)) await race.run(subject, dataset, plan, scale, workload);
        }
      }
    }
    const report = JSON.stringify(
      {
        browser: config.browser,
        seed: SEED,
        mode: config.mode,
        page: {
          browserVersion: await commands.linearBrowser(),
          userAgent: navigator.userAgent,
          crossOriginIsolated: globalThis.crossOriginIsolated,
          hardwareConcurrency: navigator.hardwareConcurrency,
          jsBaseline: baseline ?? null,
        },
        certificates: race.certificates,
        rows: race.rows,
        checks: race.checks,
      },
      null,
      2,
    );
    if (config.out !== null) await commands.linearReportWrite(`${config.out}.json`, report);
    console.info(`linear bench ${config.browser} ${config.mode}\n${race.table()}`);
  },
  6 * 60 * 60 * 1000,
);

/** Imports the subject's module and builds it: what a startup times from its first instant. */
async function subjectNamed(name: string, id: string): Promise<Subject> {
  const make = (module: unknown): Subject =>
    (Reflect.get(Object(module), "default") as (id: string, name: string) => Subject)(id, name);
  if (name === "embedded-dev") return make(await import("./linear/entries/embedded-dev"));
  const entry = ENTRIES[name];
  if (entry === undefined) throw new Error(`unknown bench subject ${name}`);
  return make(await import(/* @vite-ignore */ entry));
}

/**
 * The subject's memory after a workload, with the page's where Chromium measures it (the test
 * page's top frame, cross-origin isolated, which the bench launches Chromium to measure at once
 * rather than at its next collection) beside the harness's own share before any subject loaded,
 * and the page's WASM memory where a subject's engine runs on the main thread.
 */
async function measured(subject: Subject): Promise<Memory | undefined> {
  const memory = await subject.memory();
  const bytes = await commands.linearMemory();
  const page = pages.bytes();
  return {
    ...memory,
    ...(bytes === null ? {} : { jsBytes: bytes, jsBaseline: baseline }),
    ...(page === undefined ? {} : { pageWasmBytes: page }),
  };
}

async function usage(): Promise<number> {
  return (await navigator.storage.estimate()).usage ?? 0;
}
