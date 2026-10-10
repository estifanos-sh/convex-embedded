import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { Linear } from "./linear/data";
import { Race } from "./linear/measure";
import { NativeSubject } from "./linear/native";

/**
 * The Linear race in a Node process, on the addon an application loads; `tool bench --host node`
 * builds it with the bench's application and runs it. It reads the options the browser race
 * reads, from the same environment, and writes its report as `PREFIX.node.json`.
 */
const SEED = 20260924;
const env = process.env;
const numbers = (value: string | undefined, fallback: readonly number[]): readonly number[] =>
  value === undefined || value === "" ? fallback : value.split(",").map(Number);
const scales = numbers(env.EMBEDDED_LINEAR_SCALES, [10_000, 100_000]);
const operations = Number(env.EMBEDDED_LINEAR_OPERATIONS ?? 200);
const out = env.EMBEDDED_LINEAR_OUT;
const stores = env.EMBEDDED_LINEAR_STORES ?? join(process.cwd(), "node_modules/.cache/linear-node");
const run = crypto.randomUUID().slice(0, 8);
const race = new Race(
  {
    name: "node",
    trace: null,
    workloads: env.EMBEDDED_LINEAR_WORKLOADS?.split(",") ?? null,
    traceStart: () => Promise.resolve(false),
    traceStop: () => Promise.resolve(),
    memory: (subject) => subject.memory(),
    usage: () => Promise.resolve(0),
  },
  Number(env.EMBEDDED_LINEAR_BATCH ?? 500),
);

for (const scale of scales) {
  const dataset = Linear.dataset(scale, SEED);
  const plan = Linear.plan(dataset, operations);
  const subject = new NativeSubject(join(stores, `linear-${scale}-${run}.db`));
  try {
    await race.measure(subject, dataset, plan, scale);
  } finally {
    await subject.destroy();
  }
}
if (out !== undefined) {
  const path = `${out}.node.json`;
  await mkdir(dirname(path), { recursive: true });
  await writeFile(path, JSON.stringify({ browser: "node", seed: SEED, rows: race.rows }, null, 2));
}
console.info(`linear bench node\n${race.table()}`);
