import { fork } from "node:child_process";
import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { GenericId } from "convex/values";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";

/**
 * Today's protocol under typists at human rates (`typists-N`), the baseline protocol v19's
 * prototype is read against (`bench/proto.ts`, `proto-typists-N`): N devices on the addon, each a
 * process of its own as real devices are, type `operations` keystrokes each into one note already
 * holding as many characters as the scale names. Each typist has its own rate, drawn from 5–8
 * keystrokes a second, with Poisson arrivals, types runs at a cursor that jumps with probability
 * 1/20 and backspaces with probability 1/10, each keystroke a replicated mutation run on the
 * device at once.
 *
 * Each inserted character is a marker of its own (a CJK ideograph naming its typist and
 * keystroke), so every other device's watch of the note's text sees exactly when it arrived: the
 * report's `visible` is keystroke → shown on another device, one sample per keystroke and other
 * device, from the epoch clocks of the processes on one machine. `local` is the device's own
 * mutation. The run converges when every device shows one text, which is then compared with the
 * deployment's copy (`deploymentMatches`).
 */
const env = process.env;
const url = env.EMBEDDED_BENCH_URL;
const workload = env.EMBEDDED_LINEAR_PHASE;
const scale = Number(env.EMBEDDED_LINEAR_SCALES ?? 1000);
const operations = Number(env.EMBEDDED_LINEAR_OPERATIONS ?? 200);
const out = env.EMBEDDED_LINEAR_OUT;
const stores = env.EMBEDDED_LINEAR_STORES ?? join(process.cwd(), "node_modules/.cache/replication");
const count = Number(/^typists-(\d+)$/.exec(workload ?? "")?.[1]);
if (url === undefined || workload === undefined || !Number.isInteger(count))
  throw new Error("the typists bench needs EMBEDDED_BENCH_URL and EMBEDDED_LINEAR_PHASE typists-N");

const seed = makeFunctionReference<"mutation">("notes:seed");
const type = makeFunctionReference<"mutation">("notes:type");
const edit = makeFunctionReference<"mutation">("notes:edit");
const list = makeFunctionReference<"query">("notes:list");
const text = makeFunctionReference<"query">("notes:text");

const MARKS = 0x4e00;
const now = () => performance.timeOrigin + performance.now();

/** What the parent tells a typist, and what a typist reports. */
type Order = { go: "type"; at: number } | { go: "idle" } | { go: "show" } | { go: "close" };
type Report =
  | { done: "ready" }
  | { done: "typed"; born: [string, number][]; local: number[]; failed: string[] }
  | { done: "idle" }
  | { done: "shown"; text: string; seen: [string, number][] }
  | { done: "closed" };

const role = env.EMBEDDED_TYPIST;
if (role === undefined) await parent();
else await typist(Number(role));

/** One device: opens, types on `go`, and reports what it typed and when it saw others' markers. */
async function typist(index: number): Promise<void> {
  // A typist whose parent is gone, however it went, has no one to report to: it ends.
  process.on("disconnect", () => process.exit(1));
  const run = env.EMBEDDED_TYPISTS_RUN!;
  // Each device's store in a directory of its own, as on a device.
  const replica = new Replica(join(stores, `typists-${run}-t${index}`, "store.db"), url!);
  const send = (report: Report) => process.send!(report);
  const seen = new Map<string, number>();
  let shown = "";
  let showing = false;
  await replica.open(true);
  const held = await replica.until<{ page: { _id: GenericId<"notes"> }[] }>(
    list,
    { run, paginationOpts: { numItems: 1, cursor: null } },
    (answer) => answer.page.length === 1,
  );
  const id = held.page[0]!._id;
  await new Promise<void>((ready) => {
    replica.watch<string | null>(text, { id }, (answer) => {
      if (answer === null) return;
      const at = now();
      shown = answer;
      for (const ch of answer) {
        const code = ch.codePointAt(0)! - MARKS;
        if (code < 0 || Math.floor(code / 1000) === index || seen.has(ch)) continue;
        seen.set(ch, at);
      }
      if (showing) send({ done: "shown", text: shown, seen: [] });
      if (answer.length >= scale) ready();
    });
  });
  let random = 7 + index * 7919;
  const pick = (bound: number) => {
    random = (random * 1103515245 + 12345) % 2147483648;
    return bound <= 0 ? 0 : random % (bound + 1);
  };
  const uniform = () => pick(999_999) / 1_000_000;
  const len = () => Array.from(shown).length;
  process.on("message", (order: Order) => {
    void (async () => {
      if (order.go === "type") {
        const born: [string, number][] = [];
        const local: number[] = [];
        /** Keystrokes the device's own mutation refused, which today's protocol does (finding 60). */
        const failed: string[] = [];
        const rate = 5 + pick(300) / 100;
        let cursor = pick(len());
        let due = order.at;
        const typed: Promise<void>[] = [];
        for (let at = 0; at < operations; at += 1) {
          due += (-Math.log(1 - uniform()) * 1000) / rate;
          await new Promise((resolve) => setTimeout(resolve, Math.max(0, due - now())));
          if (pick(19) === 0) cursor = pick(len());
          cursor = Math.min(cursor, len());
          const back = cursor > 0 && pick(9) === 0;
          const arrived = now();
          const ch = String.fromCodePoint(MARKS + index * 1000 + at);
          if (!back) born.push([ch, arrived]);
          typed.push(
            replica
              .mutation(edit, {
                id,
                pos: back ? cursor - 1 : cursor,
                remove: back ? 1 : 0,
                text: back ? "" : ch,
              })
              .then(
                () => {
                  local.push(now() - arrived);
                },
                (error: unknown) => {
                  failed.push(String(error).slice(0, 200));
                  if (!back) born.pop();
                },
              ),
          );
          cursor += back ? -1 : 1;
        }
        await Promise.all(typed);
        send({ done: "typed", born, local, failed });
      } else if (order.go === "idle") {
        await replica.idle();
        send({ done: "idle" });
      } else if (order.go === "show") {
        showing = true;
        send({ done: "shown", text: shown, seen: [...seen] });
      } else {
        await replica.destroy();
        send({ done: "closed" });
        process.exit(0);
      }
    })();
  });
  send({ done: "ready" });
}

/** Seeds the note, runs one typist process a device, and reports what they saw. */
async function parent(): Promise<void> {
  const stage = { at: "start", detail: (): string => "" };
  const guard = setTimeout(
    () => {
      console.error(`bench stalled past its guard at: ${stage.at}`);
      console.error(stage.detail());
      process.exit(2);
    },
    Number(env.EMBEDDED_BENCH_GUARD_MS ?? 1_200_000),
  );
  const run = crypto.randomUUID().slice(0, 8);
  const hosted = new ConvexHttpClient(url!);
  const [note] = (await hosted.mutation(seed, { run, count: 1 })) as GenericId<"notes">[];
  stage.at = "prefill";
  for (let at = 0; at < scale; at += 50_000)
    await hosted.mutation(type, {
      id: note!,
      text: "abcdefghijklmnopqrstuvwxyz ".repeat(1852).slice(0, Math.min(50_000, scale - at)),
    });
  const script = fileURLToPath(import.meta.url);
  const reports: Report[][] = [];
  const children: ReturnType<typeof fork>[] = [];
  const reap = () => {
    for (const child of children) if (child.exitCode === null) child.kill();
  };
  // Every way out (an end, a failure, the guard's exit, a signal) takes the typists with it.
  process.on("exit", reap);
  for (const signal of ["SIGTERM", "SIGINT"] as const)
    process.on(signal, () => {
      reap();
      process.exit(1);
    });
  for (let index = 0; index < count; index += 1) {
    reports.push([]);
    const child = fork(script, [], {
      env: { ...env, EMBEDDED_TYPIST: String(index), EMBEDDED_TYPISTS_RUN: run },
    });
    child.on("exit", (code) => {
      if (code !== 0) {
        console.error(`typist ${index} exited ${code} at ${stage.at}`);
        process.exit(1);
      }
    });
    children.push(child);
  }
  const listeners: ((index: number, report: Report) => void)[] = [];
  children.forEach((child, index) =>
    child.on("message", (report: Report) => {
      reports[index]!.push(report);
      for (const listener of [...listeners]) listener(index, report);
    }),
  );
  /** Resolves with each typist's first report of kind `done`. */
  const all = <K extends Report["done"]>(done: K): Promise<Extract<Report, { done: K }>[]> =>
    new Promise((resolve) => {
      const got = new Map<number, Extract<Report, { done: K }>>();
      const listener = (index: number, report: Report) => {
        if (report.done !== done || got.has(index)) return;
        got.set(index, report as Extract<Report, { done: K }>);
        if (got.size === count) {
          listeners.splice(listeners.indexOf(listener), 1);
          resolve(children.map((_, at) => got.get(at)!));
        }
      };
      listeners.push(listener);
      for (const [index, held] of reports.entries())
        for (const report of held) listener(index, report);
    });
  stage.at = "open";
  await all("ready");
  const started = now();
  for (const child of children) child.send({ go: "type", at: started } satisfies Order);
  stage.at = "type";
  const typed = await all("typed");
  const finished = now();
  stage.at = "idle";
  for (const child of children) child.send({ go: "idle" } satisfies Order);
  await all("idle");
  stage.at = "converge";
  const texts = new Map<number, string>();
  const agreed = new Promise<string>((resolve) => {
    listeners.push((index, report) => {
      if (report.done !== "shown") return;
      texts.set(index, report.text);
      const first = texts.get(0);
      if (texts.size === count && [...texts.values()].every((shown) => shown === first))
        resolve(first!);
    });
  });
  stage.detail = () =>
    JSON.stringify([...texts].map(([index, shown]) => [index, shown.length, shown.slice(-30)]));
  const showing = all("shown");
  for (const child of children) child.send({ go: "show" } satisfies Order);
  const seen = (await showing).map((report) => report.seen);
  const shown = await agreed;
  const ended = now();
  const deployed = (await hosted.query(text, { id: note! })) as string;
  const closed = all("closed");
  for (const child of children) child.send({ go: "close" } satisfies Order);
  await closed;

  const born = new Map<string, number>();
  for (const report of typed) for (const [ch, at] of report.born) born.set(ch, at);
  const visible: number[] = [];
  for (const held of seen)
    for (const [ch, at] of held) {
      const from = born.get(ch);
      if (from !== undefined) visible.push(at - from);
    }
  const quantiles = (values: readonly number[]) => {
    const sorted = [...values].sort((a, b) => a - b);
    const at = (q: number) => sorted[Math.min(sorted.length - 1, Math.floor(q * sorted.length))];
    return { p50: at(0.5), p90: at(0.9), p99: at(0.99), count: sorted.length };
  };
  const row: Row = {
    browser: "node",
    scale,
    subject: "embedded",
    workload: workload!,
    phase: "once",
    ops: operations * count,
    ms: ended - started,
    io: undefined,
    memory: { process: Footprint.read() },
  };
  const report = {
    browser: "node",
    rows: [row],
    timed: [started / 1000, ended / 1000],
    visible: quantiles(visible),
    local: quantiles(typed.flatMap((held) => held.local)),
    failed: typed.map((held) => held.failed.length),
    failure: typed.flatMap((held) => held.failed).slice(0, 3),
    convergeMs: ended - finished,
    deploymentMatches: shown === deployed,
    ...(shown === deployed
      ? {}
      : {
          lengths: { devices: Array.from(shown).length, deployment: Array.from(deployed).length },
        }),
  };
  if (out !== undefined) {
    const path = `${out}.backend.${scale}.${workload}.json`;
    await mkdir(dirname(path), { recursive: true });
    await writeFile(path, JSON.stringify(report, null, 2));
  }
  console.info(`typists bench ${workload}: ${JSON.stringify(report)}`);
  clearTimeout(guard);
}
