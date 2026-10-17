import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { HeapCounter } from "./linear/counter";
import { Linear } from "./linear/data";
import { Race } from "./linear/measure";
import { NativeSubject } from "./linear/native";
import { linearSizes } from "./linear/sizes";

/**
 * The Linear race in a Node or Bun process, on the addon an application loads; `tool bench --host
 * node` (or `bun`) builds it with the bench's application and runs it under that runtime. It reads
 * the options the browser race reads, from the same environment.
 *
 * With `EMBEDDED_LINEAR_PHASE` it runs one phase of one scale and keeps the store: `load`, then
 * each workload in a process of its own over the store `EMBEDDED_LINEAR_RUN` names, so each
 * process's `maxRSS` is that phase's alone. It writes `PREFIX.HOST.SCALE.PHASE.json`, which
 * `tool bench` gathers into `PREFIX.HOST.json`; without a phase it races every scale whole.
 */
const SEED = 20260924;
const host = process.versions.bun === undefined ? "node" : "bun";
const env = process.env;
const numbers = (value: string | undefined, fallback: readonly number[]): readonly number[] =>
  value === undefined || value === "" ? fallback : value.split(",").map(Number);
const scales = numbers(env.EMBEDDED_LINEAR_SCALES, [10_000, 100_000]);
const operations = Number(env.EMBEDDED_LINEAR_OPERATIONS ?? 200);
const out = env.EMBEDDED_LINEAR_OUT;
const phase = env.EMBEDDED_LINEAR_PHASE;
const stores = env.EMBEDDED_LINEAR_STORES ?? join(process.cwd(), "node_modules/.cache/linear-node");
const run = env.EMBEDDED_LINEAR_RUN ?? crypto.randomUUID().slice(0, 8);
const addon = env.CONVEX_EMBEDDED_NATIVE;
const counter =
  env.EMBEDDED_LINEAR_HEAP === "1" && addon !== undefined ? HeapCounter.open(addon) : undefined;
const race = new Race(
  {
    name: host,
    trace: null,
    workloads: env.EMBEDDED_LINEAR_WORKLOADS?.split(",") ?? null,
    traceStart: () => Promise.resolve(false),
    traceStop: () => Promise.resolve(),
    memory: (subject) => subject.memory(),
    usage: () => Promise.resolve(0),
  },
  Number(env.EMBEDDED_LINEAR_BATCH ?? 500),
  linearSizes(env),
);

for (const scale of scales) {
  const dataset = Linear.dataset(scale, SEED);
  const plan = Linear.plan(dataset, operations);
  const subject = new NativeSubject(join(stores, `linear-${scale}-${run}.db`), counter);
  if (phase === undefined) {
    try {
      await race.measure(subject, dataset, plan, scale);
    } finally {
      await subject.destroy();
    }
  } else if (phase === "load") {
    await race.load(subject, dataset, scale);
    await subject.save();
  } else {
    const workload = Race.WORKLOADS.find((name) => name === phase);
    if (workload === undefined) {
      throw new Error(`unknown bench phase ${phase}; one of load, ${Race.WORKLOADS.join(", ")}`);
    }
    await subject.restore();
    await race.run(subject, dataset, plan, scale, workload);
  }
}
if (out !== undefined) {
  const path =
    phase === undefined
      ? `${out}.${host}.json`
      : `${out}.${host}.${scales.join("-")}.${phase}.json`;
  await mkdir(dirname(path), { recursive: true });
  await writeFile(
    path,
    JSON.stringify(
      {
        browser: host,
        seed: SEED,
        certificates: race.certificates,
        rows: race.rows,
        checks: race.checks,
      },
      null,
      2,
    ),
  );
}
console.info(`linear bench ${host}\n${race.table()}`);
