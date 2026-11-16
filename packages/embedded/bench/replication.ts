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
import { Wire } from "./linear/wire";

import type { Withheld } from "../../../docs/spec/fields/disclosure.yaml";
import type { Unreturned } from "../../../docs/spec/sync/pages.yaml";

/**
 * The replication workloads in a Node process: a device on the addon an application loads,
 * replicating with the private backend `run.ts --venue backend` started and deployed the
 * bench's application to, and a second client writing through that backend's HTTP API. Each runs
 * in a process of its own, so its `maxRSS` is its own, over notes of a run of its own:
 *
 * Every workload but `remote-edits-hidden` holds the notes whole, as only a page that returns a row
 * keeps it on the device and lets the device write it ({@link Unreturned}, {@link Withheld}):
 *
 * - `remote-edits`: the device holds every note while the second client edits each once and the
 *   device edits one; timed until the device's page shows every edit.
 * - `catch-up`: the device goes offline holding the notes, the second client types `operations`
 *   keystrokes into every note, and the device comes back; timed until its page shows them all.
 *   `EMBEDDED_CATCHUP_RESTARTS` closes and reopens its store that many times on the way, each
 *   once an equal share more of the keystrokes shows.
 * - `push`: the device goes offline and types `operations` keystrokes round the notes; timed from
 *   coming back online until the deployment holds them all.
 * - `remote-edits-hidden`: as `remote-edits`, the device holding a list that reads no
 *   collaborative field; timed until a note the second client inserts after its edits shows.
 * - `push-refused`: as `push`, with every other note deleted meanwhile, so half the replays are
 *   refused; timed until every replay has settled.
 * - `keystrokes`: the device types `operations` keystrokes into one note already holding as many
 *   characters as the scale names, each awaited until the
 *   deployment's own subscription shows it (its push latency); the device's socket bytes are
 *   counted.
 * - `text-catch-up`: the device goes offline holding one note, the second client types
 *   `operations` keystrokes into it, and the device comes back; timed until it shows them all.
 *
 * With `EMBEDDED_BENCH_PLAIN_URL`, `push`, `remote-edits`, `remote-edits-hidden`, `keystrokes` and
 * `catch-up` then run plain Convex's control there: its own clients over plain rows doing the same,
 * timed the same way (`plain`).
 *
 * It writes `PREFIX.backend.NOTES.WORKLOAD.json`, rows as the Linear race writes them with the
 * timed part's bounds in epoch seconds (`timed`), which the backend's logs are read by, and logs
 * the totals of the device's spans over the timed part (`replication split`): where its time went.
 */
const env = process.env;
const url = env.EMBEDDED_BENCH_URL;
const plainUrl = env.EMBEDDED_BENCH_PLAIN_URL;
const workload = env.EMBEDDED_LINEAR_PHASE;
const notes = Number(env.EMBEDDED_LINEAR_SCALES ?? 200);
const operations = Number(env.EMBEDDED_LINEAR_OPERATIONS ?? 200);
/** Times `catch-up` closes and reopens its device's store while it catches up. */
const restarts = Number(env.EMBEDDED_CATCHUP_RESTARTS ?? 0);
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
const rows = makeFunctionReference<"query">("notes:rows");
const plainSeed = makeFunctionReference<"mutation">("controls:seed");
const plainSet = makeFunctionReference<"mutation">("controls:set");
const plainKeyed = makeFunctionReference<"mutation">("controls:keyed");
const plainRows = makeFunctionReference<"query">("controls:rows");
const plainHeads = makeFunctionReference<"query">("controls:heads");

interface Listed {
  page: { _id: GenericId<"notes">; length: number }[];
}

interface Whole {
  page: { _id: GenericId<"notes">; body: { text: string } }[];
}

interface Bodies {
  page: { body: string }[];
}

const typedBy = (texts: readonly string[]) =>
  texts.reduce((total, text) => total + text.split("h").length - 1, 0);

/** Each edit's lag: from its send until a subscriber's answer first shows it. */
class Lag {
  readonly #sent: number[] = [];
  readonly latencies: number[] = [];
  #waiting: { count: number; resolve: () => void } | undefined;

  send(): void {
    this.#sent.push(performance.now());
  }

  show(count: number): void {
    const now = performance.now();
    for (let at = this.latencies.length; at < Math.min(count, this.#sent.length); at += 1)
      this.latencies.push(now - this.#sent[at]!);
    if (this.#waiting !== undefined && this.latencies.length >= this.#waiting.count)
      this.#waiting.resolve();
  }

  until(count: number): Promise<void> {
    if (this.latencies.length >= count) return Promise.resolve();
    return new Promise((resolve) => {
      this.#waiting = { count, resolve };
    });
  }
}

const spread = (latencies: readonly number[]) => {
  const sorted = [...latencies].sort((a, b) => a - b);
  const quantile = (q: number) =>
    sorted[Math.min(sorted.length - 1, Math.floor(q * sorted.length))] ?? 0;
  return sorted.length === 0 ? undefined : { p50: quantile(0.5), p90: quantile(0.9) };
};

/**
 * Notes one hosted mutation types into: each patch of a collaborative field reads index ranges and
 * runs nested component calls, so a batch stays within Convex's 4,096 ranges and its 1 s of
 * execution even on a machine other work shares.
 */
const TYPED_NOTES = 10;

/**
 * A hang guard: a workload that stalls past `EMBEDDED_BENCH_GUARD_MS` (default 20 minutes) fails
 * loudly, naming the stage it stalled in, instead of waiting forever. It decides no outcome.
 */
const stage = { at: "start" };
const guard = setTimeout(
  () => {
    console.error(`bench stalled past its guard at: ${stage.at}`);
    process.exit(2);
  },
  Number(process.env.EMBEDDED_BENCH_GUARD_MS ?? 1_200_000),
);

const run = crypto.randomUUID().slice(0, 8);
const hosted = new ConvexHttpClient(url);
const single = workload === "keystrokes" || workload === "text-catch-up";
const listArgs = { run, paginationOpts: { numItems: single ? 1 : notes, cursor: null } };
const typed = (answer: Listed) => answer.page.reduce((total, note) => total + note.length, 0);
const whole = (answer: Whole) =>
  answer.page.reduce((total, note) => total + note.body.text.length, 0);
const wire = new Wire();
/** When the device last received a transition: an edit's lag splits there. */
let transitioned = 0;
const replica = new Replica(join(stores, `replication-${workload}-${run}.db`), url, {
  taps: {
    sent: wire.taps.sent,
    received: (text) => {
      wire.taps.received(text);
      if (text.includes('"Transition"')) transitioned = performance.now();
    },
  },
});
const latencies: number[] = [];
/** Of `remote-edits`' lag: each hosted mutation's round trip, and each answer's turn on the device. */
const parts: { written: number[]; applied: number[] } = { written: [], applied: [] };

const hostedIds = (await hosted.mutation(seed, {
  run,
  count: single ? 1 : notes,
})) as GenericId<"notes">[];
// The keystrokes type into a note already holding `notes` characters: the scale is the field's
// size, written by hosted mutations below the 65,536 scalars one insertion holds.
const prefill = workload === "keystrokes" ? notes : 0;
stage.at = "prefill";
for (let at = 0; at < prefill; at += 50_000)
  await hosted.mutation(type, {
    id: hostedIds[0]!,
    text: "abcdefghijklmnopqrstuvwxyz ".repeat(1852).slice(0, Math.min(50_000, prefill - at)),
  });
stage.at = "open";
await replica.open(true);
stage.at = "held";
// The hidden workload holds no list of the notes' text: only its own list of their ids.
const held =
  workload === "remote-edits-hidden"
    ? ({ page: [] } satisfies Whole)
    : await replica.hold<Whole>(
        rows,
        listArgs,
        (answer) => answer.page.length === (single ? 1 : notes),
      );
const first = held.page[0]?._id;
stage.at = workload ?? "";

let expected = 0;
let started = 0;
const begin = () => {
  replica.split.clear();
  wire.clear();
  counter?.start();
  started = performance.now();
};
/** Seconds since the epoch, as the backend's logs stamp each execution. */
const epoch = (at: number) => (performance.timeOrigin + at) / 1000;
interface Control {
  ms: number;
  latency?: { p50: number; p90: number } | undefined;
}

const plainPush = async (at: string): Promise<Control> => {
  stage.at = "push: plain";
  const ids: string[] = await new ConvexHttpClient(at).mutation(plainSeed, { run, count: notes });
  const client = new ConvexClient(at);
  const sent: Promise<unknown>[] = [];
  const began = performance.now();
  for (let typed = 0; typed < operations; typed += 1) {
    const id = ids[typed % ids.length];
    const body = "d".repeat(1 + Math.floor(typed / ids.length));
    if (id !== undefined) sent.push(client.mutation(plainSet, { id, body }));
  }
  await Promise.all(sent);
  const ms = performance.now() - began;
  await client.close();
  return { ms };
};

const plainEdits = async (at: string): Promise<Control> => {
  stage.at = "remote-edits: plain";
  const writer = new ConvexHttpClient(at);
  await writer.mutation(plainSeed, { run, count: notes });
  const client = new ConvexClient(at);
  const lag = new Lag();
  const args = { run, paginationOpts: { numItems: notes, cursor: null } };
  const loaded = new Promise<void>((resolve) => {
    client.onUpdate(plainRows, args, (answer: Bodies) => {
      lag.show(typedBy(answer.page.map((row) => row.body)));
      if (answer.page.length === notes) resolve();
    });
  });
  await loaded;
  const began = performance.now();
  const own = client.mutation(plainKeyed, { rows: [{ run, n: 0 }], text: "d" });
  for (let n = 0; n < notes; n += 1) {
    lag.send();
    await writer.mutation(plainKeyed, { rows: [{ run, n }], text: "h" });
  }
  await own;
  await lag.until(notes);
  const ms = performance.now() - began;
  await client.close();
  return { ms, latency: spread(lag.latencies) };
};

const plainHidden = async (at: string): Promise<Control> => {
  stage.at = "remote-edits-hidden: plain";
  const writer = new ConvexHttpClient(at);
  await writer.mutation(plainSeed, { run, count: notes });
  const client = new ConvexClient(at);
  const lag = new Lag();
  const args = { run, paginationOpts: { numItems: notes + 1, cursor: null } };
  const loaded = new Promise<void>((resolve) => {
    client.onUpdate(plainHeads, args, (answer: { page: unknown[] }) => {
      lag.show(answer.page.length - notes);
      if (answer.page.length === notes) resolve();
    });
  });
  await loaded;
  const began = performance.now();
  for (let n = 0; n < notes; n += 1)
    await writer.mutation(plainKeyed, { rows: [{ run, n }], text: "h" });
  lag.send();
  await writer.mutation(plainSeed, { run, count: 1, from: notes });
  await lag.until(1);
  const ms = performance.now() - began;
  await client.close();
  return { ms, latency: spread(lag.latencies) };
};

const plainKeystrokes = async (at: string): Promise<Control> => {
  stage.at = "keystrokes: plain";
  await new ConvexHttpClient(at).mutation(plainSeed, { run, count: 1, bytes: prefill });
  const typist = new ConvexClient(at);
  const watcher = new ConvexClient(at);
  const lag = new Lag();
  let base: number | undefined;
  const args = { run, paginationOpts: { numItems: 1, cursor: null } };
  const loaded = new Promise<void>((resolve) => {
    watcher.onUpdate(plainRows, args, (answer: Bodies) => {
      const length = answer.page[0]?.body.length;
      if (length === undefined) return;
      base ??= length;
      lag.show(length - base);
      resolve();
    });
  });
  await loaded;
  const began = performance.now();
  for (let typed = 1; typed <= operations; typed += 1) {
    lag.send();
    await typist.mutation(plainKeyed, { rows: [{ run, n: 0 }], text: "d" });
    await lag.until(typed);
  }
  const ms = performance.now() - began;
  await typist.close();
  await watcher.close();
  return { ms, latency: spread(lag.latencies) };
};

const plainCatchUp = async (at: string): Promise<Control> => {
  stage.at = "catch-up: plain";
  const writer = new ConvexHttpClient(at);
  await writer.mutation(plainSeed, { run, count: notes });
  const all = Array.from({ length: notes }, (_, n) => ({ run, n }));
  for (let typed = 0; typed < operations; typed += 1)
    await writer.mutation(plainKeyed, { rows: all, text: "h" });
  const began = performance.now();
  const client = new ConvexClient(at);
  const args = { run, paginationOpts: { numItems: notes, cursor: null } };
  await new Promise<void>((resolve) => {
    client.onUpdate(plainRows, args, (answer: Bodies) => {
      if (typedBy(answer.page.map((row) => row.body)) === notes * operations) resolve();
    });
  });
  const ms = performance.now() - began;
  await client.close();
  return { ms };
};

const controls: Partial<Record<string, (at: string) => Promise<Control>>> = {
  push: plainPush,
  "remote-edits": plainEdits,
  "remote-edits-hidden": plainHidden,
  keystrokes: plainKeystrokes,
  "catch-up": plainCatchUp,
};

if (workload === "remote-edits") {
  const lag = new Lag();
  const stop = replica.watch<Whole>(rows, listArgs, (answer) => {
    const shown = lag.latencies.length;
    lag.show(typedBy(answer.page.map((note) => note.body.text)));
    if (lag.latencies.length > shown) parts.applied.push(performance.now() - transitioned);
  });
  begin();
  const device = replica.mutation(type, { id: first!, text: "d" });
  for (const id of hostedIds) {
    lag.send();
    const sent = performance.now();
    await hosted.mutation(type, { id, text: "h" });
    parts.written.push(performance.now() - sent);
  }
  await device;
  expected = notes + 1;
  await replica.until<Whole>(rows, listArgs, (answer) => whole(answer) === expected);
  stop();
  latencies.push(...lag.latencies);
} else if (workload === "catch-up") {
  await replica.close();
  for (let at = 0; at < operations; at += 1) {
    const groups: Promise<unknown>[] = [];
    for (let from = 0; from < hostedIds.length; from += TYPED_NOTES)
      groups.push(
        hosted.mutation(typeAll, { ids: hostedIds.slice(from, from + TYPED_NOTES), text: "h" }),
      );
    await Promise.all(groups);
  }
  expected = notes * operations;
  begin();
  stage.at = "catch-up: reopened";
  await replica.open(true);
  for (let restart = 1; restart <= restarts; restart++) {
    const shown = Math.floor((expected * restart) / (restarts + 1));
    await replica.hold<Whole>(rows, listArgs, (answer) => {
      stage.at = `catch-up: ${whole(answer)} of ${shown} shown before restart ${restart}`;
      return whole(answer) >= shown;
    });
    await replica.close();
    stage.at = `catch-up: reopened after restart ${restart}`;
    await replica.open(true);
  }
  await replica.until<Whole>(rows, listArgs, (answer) => {
    stage.at = `catch-up: ${whole(answer)} of ${expected} shown`;
    return whole(answer) === expected;
  });
} else if (workload === "push") {
  const ids = held.page.map((note) => note._id);
  await replica.close();
  await replica.open(false);
  for (let at = 0; at < operations; at += 1) {
    await replica.mutation(type, { id: ids[at % ids.length]!, text: "d" });
  }
  await replica.close();
  expected = operations;
  // The deployment's own subscription answers each time what it reads changes. It lists only
  // the notes the device typed into, the first in the list's order: a hosted read of every
  // note's collaborative fields crosses a query's 4,096 reads at 1,000 notes.
  const watcher = new ConvexClient(url);
  const typedInto = {
    run,
    paginationOpts: { numItems: Math.min(notes, operations), cursor: null },
  };
  const landed = new Promise<void>((resolve) => {
    const stop = watcher.onUpdate(list, typedInto, (answer) => {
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
  await replica.hold<{ page: string[] }>(idList, listed, (answer) => answer.page.length === notes);
  begin();
  for (const id of hostedIds) await hosted.mutation(type, { id, text: "h" });
  const sent = performance.now();
  await hosted.mutation(seed, { run, count: 1 });
  expected = notes;
  await replica.until<{ page: string[] }>(
    idList,
    listed,
    (answer) => answer.page.length === notes + 1,
  );
  latencies.push(performance.now() - sent);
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
} else if (workload === "keystrokes") {
  // The device holds its note while it types, so the note stays among the rows it keeps.
  void replica.until<Whole>(rows, listArgs, () => false);
  const watcher = new ConvexClient(url);
  let shown = 0;
  let waiting: { length: number; resolve: () => void } | undefined;
  watcher.onUpdate(
    list,
    listArgs,
    (answer) => {
      shown = typed(answer as Listed);
      if (waiting !== undefined && shown >= waiting.length) waiting.resolve();
    },
    (error) => {
      console.error(`keystrokes: the deployment's list failed: ${error.message}`);
      process.exit(1);
    },
  );
  begin();
  for (let at = 1; at <= operations; at += 1) {
    const sent = performance.now();
    stage.at = `keystroke ${at} mutation (shown ${shown})`;
    await replica.mutation(type, { id: first!, text: "d" });
    stage.at = `keystroke ${at} shown ${shown} of ${prefill + at}`;
    if (shown < prefill + at)
      await new Promise<void>((resolve) => {
        waiting = { length: prefill + at, resolve };
      });
    latencies.push(performance.now() - sent);
  }
  expected = operations;
  await watcher.close();
} else if (workload === "text-catch-up") {
  await replica.close();
  for (let at = 0; at < operations; at += 1)
    await hosted.mutation(type, { id: hostedIds[0]!, text: "h" });
  expected = operations;
  begin();
  await replica.open(true);
  await replica.until<Whole>(rows, listArgs, (answer) => whole(answer) === expected);
} else {
  throw new Error(
    `unknown replication workload ${workload}; one of remote-edits, remote-edits-hidden, catch-up, push, push-refused, keystrokes, text-catch-up`,
  );
}
const ended = performance.now();
const ms = ended - started;
const memory: Memory = {
  process: Footprint.read(),
  ...(counter === undefined ? {} : { heap: counter.read() }),
};
await replica.destroy();
const control = controls[workload];
const plain = plainUrl === undefined || control === undefined ? undefined : await control(plainUrl);

const latency = spread(latencies);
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
  const report = {
    browser: "node",
    rows: [row],
    timed,
    wire: { sent: wire.sent, received: wire.received },
    ...(latency === undefined ? {} : { latency }),
    ...(parts.written.length === 0
      ? {}
      : { parts: { written: spread(parts.written), applied: spread(parts.applied) } }),
    ...(plain === undefined ? {} : { plain }),
  };
  await writeFile(path, JSON.stringify(report, null, 2));
}
const split = [...replica.split].filter(([key, value]) => value !== 0 && !key.startsWith("queued"));
console.info(`replication split ${workload}: ${JSON.stringify(Object.fromEntries(split))}`);
console.info(`replication bench ${workload}: ${ms.toFixed(1)} ms over ${expected} edits`);
if (latency !== undefined)
  console.info(
    `replication lag ${workload}: p50 ${latency.p50.toFixed(1)} ms, p90 ${latency.p90.toFixed(1)} ms over ${latencies.length}`,
  );
if (parts.written.length > 0)
  console.info(
    `replication parts ${workload}: ${JSON.stringify({ written: spread(parts.written), applied: spread(parts.applied), answers: parts.applied.length })}`,
  );
if (plain !== undefined)
  console.info(
    `replication bench ${workload} plain: ${plain.ms.toFixed(1)} ms${plain.latency === undefined ? "" : `, lag p50 ${plain.latency.p50.toFixed(1)} ms, p90 ${plain.latency.p90.toFixed(1)} ms`}`,
  );
clearTimeout(guard);
