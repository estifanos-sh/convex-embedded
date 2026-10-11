import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { ConvexClient, ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { GenericId } from "convex/values";

import { HeapCounter } from "./linear/counter";
import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import type { Memory } from "./linear/probe";
import { Replica } from "./linear/replica";

/**
 * The replication workloads in a Node process: a device on the addon an application loads,
 * replicating with the private backend `tool bench --venue backend` started and deployed the
 * bench's application to, and a second client writing through that backend's HTTP API. Each runs
 * in a process of its own, so its `maxRSS` is its own, over notes of a run of its own:
 *
 * - `remote-edits`: the device holds a list of every note while the second client edits each once
 *   and the device edits one; timed until the device's list shows every edit.
 * - `catch-up`: the device goes offline holding the list, the second client types `operations`
 *   keystrokes into every note, and the device comes back; timed until its list shows them all.
 * - `push`: the device goes offline and types `operations` keystrokes round the notes; timed from
 *   coming back online until the deployment holds them all.
 * - `remote-edits-hidden`: as `remote-edits`, the device holding a list that reads no
 *   collaborative field; timed until a note the second client inserts after its edits shows.
 * - `push-refused`: as `push`, with every other note deleted meanwhile, so half the replays are
 *   refused; timed until every replay has settled.
 *
 * It writes `PREFIX.backend.NOTES.WORKLOAD.json`, rows as the Linear race writes them with the
 * timed part's bounds in epoch seconds (`timed`), which the backend's logs are read by, and logs
 * the totals of the device's spans over the timed part (`replication split`): where its time went.
 */
const env = process.env;
const url = env.EMBEDDED_BENCH_URL;
const workload = env.EMBEDDED_LINEAR_PHASE;
const notes = Number(env.EMBEDDED_LINEAR_SCALES ?? 200);
const operations = Number(env.EMBEDDED_LINEAR_OPERATIONS ?? 200);
const out = env.EMBEDDED_LINEAR_OUT;
const stores = env.EMBEDDED_LINEAR_STORES ?? join(process.cwd(), "node_modules/.cache/replication");
const addon = env.CONVEX_EMBEDDED_NATIVE;
const counter =
  env.EMBEDDED_LINEAR_HEAP === "1" && addon !== undefined ? HeapCounter.open(addon) : undefined;
if (url === undefined || workload === undefined) {
  throw new Error("the replication bench needs EMBEDDED_BENCH_URL and EMBEDDED_LINEAR_PHASE");
}

const seed = makeFunctionReference<"mutation">("notes:seed");
const type = makeFunctionReference<"mutation">("notes:type");
const typeAll = makeFunctionReference<"mutation">("notes:typeAll");
const remove = makeFunctionReference<"mutation">("notes:remove");
const idList = makeFunctionReference<"query">("notes:ids");
const list = makeFunctionReference<"query">("notes:list");

interface Listed {
  page: { _id: GenericId<"notes">; length: number }[];
}

/** Notes one hosted mutation types into: each patch of a collaborative field reads index ranges. */
const TYPED_NOTES = 25;

const run = crypto.randomUUID().slice(0, 8);
const hosted = new ConvexHttpClient(url);
const listArgs = { run, paginationOpts: { numItems: notes, cursor: null } };
const typed = (answer: Listed) => answer.page.reduce((total, note) => total + note.length, 0);
const replica = new Replica(join(stores, `replication-${workload}-${run}.db`), url);

const hostedIds = (await hosted.mutation(seed, { run, count: notes })) as GenericId<"notes">[];
await replica.open(true);
// The hidden workload holds no list of the notes' text: only its own list of their ids.
const held =
  workload === "remote-edits-hidden"
    ? ({ page: [] } satisfies Listed)
    : await replica.until<Listed>(list, listArgs, (answer) => answer.page.length === notes);
const first = held.page[0]?._id;

let expected = 0;
let started = 0;
const begin = () => {
  replica.split.clear();
  counter?.start();
  started = performance.now();
};
/** Seconds since the epoch, as the backend's logs stamp each execution. */
const epoch = (at: number) => (performance.timeOrigin + at) / 1000;
if (workload === "remote-edits") {
  begin();
  const device = replica.mutation(type, { id: first!, text: "d" });
  for (const id of hostedIds) await hosted.mutation(type, { id, text: "h" });
  await device;
  expected = notes + 1;
  await replica.until<Listed>(list, listArgs, (answer) => typed(answer) === expected);
} else if (workload === "catch-up") {
  await replica.close();
  for (let at = 0; at < operations; at += 1) {
    for (let from = 0; from < hostedIds.length; from += TYPED_NOTES) {
      await hosted.mutation(typeAll, { ids: hostedIds.slice(from, from + TYPED_NOTES), text: "h" });
    }
  }
  expected = notes * operations;
  begin();
  await replica.open(true);
  await replica.until<Listed>(list, listArgs, (answer) => typed(answer) === expected);
} else if (workload === "push") {
  const ids = held.page.map((note) => note._id);
  await replica.close();
  await replica.open(false);
  for (let at = 0; at < operations; at += 1) {
    await replica.mutation(type, { id: ids[at % ids.length]!, text: "d" });
  }
  await replica.close();
  expected = operations;
  // The deployment's own subscription answers each time what it reads changes.
  const watcher = new ConvexClient(url);
  const landed = new Promise<void>((resolve) => {
    const stop = watcher.onUpdate(list, listArgs, (answer) => {
      if (typed(answer as Listed) !== expected) return;
      stop();
      resolve();
    });
  });
  begin();
  await replica.open(true);
  await landed;
  await watcher.close();
} else if (workload === "remote-edits-hidden") {
  // As `remote-edits`, but the device holds a list that reads no collaborative field: a remote
  // edit changes nothing it shows, and a note the second client then inserts ends the run.
  const listed = { run, paginationOpts: { numItems: notes + 1, cursor: null } };
  await replica.until<{ page: string[] }>(idList, listed, (answer) => answer.page.length === notes);
  begin();
  for (const id of hostedIds) await hosted.mutation(type, { id, text: "h" });
  await hosted.mutation(seed, { run, count: 1 });
  expected = notes;
  await replica.until<{ page: string[] }>(
    idList,
    listed,
    (answer) => answer.page.length === notes + 1,
  );
} else if (workload === "push-refused") {
  // As `push`, but the second client deletes every other note while the device is offline, so
  // half the replays are refused: each settles through `embedded:push` after its direct call.
  const ids = held.page.map((note) => note._id);
  await replica.close();
  await replica.open(false);
  for (let at = 0; at < operations; at += 1) {
    await replica.mutation(type, { id: ids[at % ids.length]!, text: "d" });
  }
  await replica.close();
  // The list orders the device's notes as the seed inserted them.
  for (const [index, id] of hostedIds.entries())
    if (index % 2 === 1) await hosted.mutation(remove, { id });
  expected = operations;
  begin();
  await replica.open(true);
  await replica.idle();
} else {
  throw new Error(
    `unknown replication workload ${workload}; one of remote-edits, remote-edits-hidden, catch-up, push, push-refused`,
  );
}
const ended = performance.now();
const ms = ended - started;
const memory: Memory = {
  process: Footprint.read(),
  ...(counter === undefined ? {} : { heap: counter.read() }),
};
await replica.destroy();

const row: Row = {
  browser: "node",
  scale: notes,
  subject: counter === undefined ? "embedded" : "embedded-heap",
  workload,
  phase: "once",
  ops: expected,
  ms,
  io: undefined,
  memory,
};
if (out !== undefined) {
  const path = `${out}.backend.${notes}.${workload}.json`;
  await mkdir(dirname(path), { recursive: true });
  const timed = [epoch(started), epoch(ended)];
  await writeFile(path, JSON.stringify({ browser: "node", rows: [row], timed }, null, 2));
}
const split = [...replica.split].filter(([key, value]) => value !== 0 && !key.startsWith("queued"));
console.info(`replication split ${workload}: ${JSON.stringify(Object.fromEntries(split))}`);
console.info(`replication bench ${workload}: ${ms.toFixed(1)} ms over ${expected} edits`);
