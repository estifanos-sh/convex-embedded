/**
 * `oracle [count] [from]`, `oracle seed <n>`: generated histories against the deployment's real
 * chunked field ({@link System}), each held to the plain-Convex {@link Model}. A run draws seeds
 * `from`..`from + count - 1`, stops at the first failure, shrinks it (devices, the seed's size,
 * each handler's correction, then steps, deleting while the same check fails with the same message
 * shape) and prints the
 * shortest failing history with its step log; `seed <n>` replays one seed and shrinks it. Every
 * line states the wall and CPU time it took, and the last the histories a second.
 */
import { performance } from "node:perf_hooks";

import { type Carried, Carry } from "./carry";
import { type History, Histories, SIZES, type Step } from "./history";
import { type Failure, System } from "./system";

/** A failure's class: its check, where it was read, and what differed, without the tokens. */
const shape = (failure: Failure): string => {
  const [where, ...rest] = failure.message.split(": ");
  const what = rest
    .join(": ")
    .replace(/"[^"]*"/g, "_")
    .replace(/[0-9]+/g, "#")
    .replace(/(_, )+_/g, "_")
    .replace(/, \.\.\./g, "")
    .replace(/[a-z]?# token\(s\)/g, "tokens")
    .slice(0, 60);
  return `${failure.check} | ${where} | ${what}`;
};
const classed = (history: History, failure: Failure): string =>
  `${history.unstarted ? "unstarted " : ""}${shape(failure)}`;

class Shrink {
  runs = 0;

  constructor(private readonly target: string) {}

  async #fails(history: History): Promise<boolean> {
    this.runs += 1;
    const ran = await new System(history).run();
    return ran.failure !== undefined && classed(history, ran.failure) === this.target;
  }

  async run(start: History): Promise<History> {
    let held = start;
    for (let moved = true; moved;) {
      moved = false;
      for (let gone = held.devices - 1; gone >= 0 && held.devices > 1; gone -= 1) {
        const fewer = Histories.without(held, gone);
        if (await this.#fails(fewer)) {
          held = fewer;
          moved = true;
        }
      }
      for (const size of SIZES) {
        if (size >= held.size) break;
        const smaller = { ...held, size };
        if (await this.#fails(smaller)) {
          held = smaller;
          moved = true;
          break;
        }
      }
      for (const [at, step] of held.steps.entries()) {
        if (step.t !== "write" || (step.run ?? 0) < 0.7) continue;
        const steps = held.steps.map((each, i) => (i === at ? { ...step, run: 0 } : each));
        const plainer = { ...held, steps };
        if (await this.#fails(plainer)) {
          held = plainer;
          moved = true;
        }
      }
      for (let chunk = Math.max(1, held.steps.length >> 1); chunk >= 1; chunk >>= 1)
        for (let at = held.steps.length - chunk; at >= 0; at -= chunk) {
          const steps = [...held.steps.slice(0, at), ...held.steps.slice(at + chunk)];
          const shorter = { ...held, steps };
          if (await this.#fails(shorter)) {
            held = shorter;
            moved = true;
          }
        }
    }
    return held;
  }
}

const seconds = (ms: number): string => `${(ms / 1000).toFixed(2)} s`;

const report = async (history: History, began: number): Promise<void> => {
  const first = await new System(history).run();
  if (first.failure === undefined) return;
  const shrinking = performance.now();
  const shrink = new Shrink(classed(history, first.failure));
  const shrunk = await shrink.run(history);
  const logged = new System(shrunk, true);
  const ran = await logged.run();
  const now = performance.now();
  process.stdout.write(
    [
      `shrunk seed ${history.seed}: ${history.steps.length} steps, ${history.devices} devices, size ${history.size} -> ${shrunk.steps.length} steps, ${shrunk.devices} devices, size ${shrunk.size} (${shrink.runs} runs, ${seconds(now - shrinking)}; command to counterexample ${seconds(now - began)})`,
      `  replay: ${JSON.stringify(shrunk)}`,
      `  kind ${shrunk.kind}; fails ${ran.failure?.check ?? "none"} at step ${ran.failure?.step ?? "-"}: ${ran.failure?.message ?? "passed when replayed"}`,
      ...logged.lines,
      "",
    ].join("\n"),
  );
};

/** `ORACLE_SKIP=hosted,plain`: the drawn histories without those steps, to tell which step a
 * class of failure needs. */
const listed = (name: string): Set<string> =>
  new Set((process.env[name] ?? "").split(",").filter((t) => t !== ""));
const skipped = listed("ORACLE_SKIP");
/** `ORACLE_SETTLE_AFTER=hosted`: each such step followed by a settle, its window closed. */
const settled = listed("ORACLE_SETTLE_AFTER");
/** `ORACLE_RUN=0`: every write's replayed handler drawn at that fraction (0 writes what its ops
 * render, so no correction), to tell whether a class needs a correction. */
const pinned = process.env.ORACLE_RUN === undefined ? undefined : Number(process.env.ORACLE_RUN);
const drawn = (seed: number): History => {
  const history = Histories.draw(seed);
  return {
    ...history,
    steps: history.steps.flatMap((step): Step[] => {
      if (skipped.has(step.t)) return [];
      const run = step.t === "write" && pinned !== undefined ? { ...step, run: pinned } : step;
      return settled.has(step.t) ? [run, { t: "settle" }] : [run];
    }),
  };
};

/** {@link Carry} at 1 and 10 records and fields: a run hands each field the call names once and
 * each record the fields it moved, at most `fields + records` entries; what each count is beside
 * the rule it replaced and a record replayed alone. */
const carry = async (): Promise<boolean> => {
  const sizes = [1, 10];
  const counted: Carried[] = [];
  for (const records of sizes)
    for (const fields of sizes) counted.push(await new Carry(records, fields).run());
  let held = true;
  for (const each of counted) {
    const bound = Math.min(each.fields, each.records) + each.records;
    held &&= each.entries <= bound;
    process.stdout.write(
      `carry: ${each.records} record(s), ${each.fields} field(s): run ${each.entries} entries ${each.bytes} B (bound ${bound}); replaced rule ${each.stood.entries} entries ${each.stood.bytes} B; each record alone ${each.alone.entries} entries ${each.alone.bytes} B; unnamed ${each.unnamed.fields} field(s) read as the row (${each.unnamed.bytes} B of head unhanded); lazy alone, predicted: ${each.lazy.calls} component read(s) (${each.lazy.calls / each.records} a record), ${each.lazy.entries} entries ${each.lazy.bytes} B still handed\n`,
    );
  }
  process.stdout.write(`carry: ${held ? "within" : "past"} fields + records\n`);
  return held;
};

const main = async (args: readonly string[]): Promise<number> => {
  const began = performance.now();
  if (args[0] === "carry") return (await carry()) ? 0 : 1;
  const cpu = process.cpuUsage();
  if (args[0] === "replay") {
    const parsed: unknown = JSON.parse(args[1] ?? "{}");
    const history = Histories.decode(parsed);
    if (history === undefined) {
      process.stdout.write("replay: not a history\n");
      return 2;
    }
    const logged = new System(history, true);
    const ran = await logged.run();
    process.stdout.write(
      [
        `replay: ${ran.failure === undefined ? "pass" : `${ran.failure.check} at step ${ran.failure.step}: ${ran.failure.message}`}`,
        ...logged.lines,
        "",
      ].join("\n"),
    );
    return ran.failure === undefined ? 0 : 1;
  }
  if (args[0] === "seed") {
    const history = drawn(Number(args[1] ?? 1));
    const ran = await new System(history).run();
    process.stdout.write(
      `seed ${history.seed}: kind ${history.kind}, size ${history.size}, ${history.devices} devices, ${history.steps.length} steps: ${ran.failure === undefined ? "pass" : `${ran.failure.check} at step ${ran.failure.step}: ${ran.failure.message}`}\n`,
    );
    await report(history, began);
    return ran.failure === undefined ? 0 : 1;
  }
  const count = Number(args[0] ?? 200);
  const from = Number(args[1] ?? 1);
  const all = args.includes("all");
  const failures = new Map<string, number[]>();
  let runs = 0;
  let commits = 0;
  let firstAt: number | undefined;
  for (let seed = from; seed < from + count; seed += 1) {
    const history = drawn(seed);
    const ran = await new System(history).run();
    runs += 1;
    commits += ran.commits;
    if (ran.failure === undefined) continue;
    const key = classed(history, ran.failure);
    const seen = failures.get(key);
    if (seen !== undefined) {
      seen.push(seed);
      continue;
    }
    failures.set(key, [seed]);
    firstAt ??= performance.now() - began;
    process.stdout.write(
      `seed ${seed} (${history.kind}, size ${history.size}): ${ran.failure.check} at step ${ran.failure.step}/${history.steps.length}: ${ran.failure.message} [${seconds(performance.now() - began)} from start, history ${runs}]\n`,
    );
    await report(history, began);
    if (!all) break;
  }
  const wall = performance.now() - began;
  const used = process.cpuUsage(cpu);
  for (const [key, seeds] of failures)
    process.stdout.write(
      `class ${key}: ${seeds.length} seed(s): ${seeds.slice(0, 12).join(" ")}\n`,
    );
  process.stdout.write(
    `oracle: ${runs} histories, ${commits} commits, ${failures.size} failure class(es); wall ${seconds(wall)}, CPU ${seconds((used.user + used.system) / 1000)}; ${(runs / (wall / 1000)).toFixed(1)} histories/s; first failure ${firstAt === undefined ? "none" : seconds(firstAt)}\n`,
  );
  const carried = await carry();
  return failures.size === 0 && carried ? 0 : 1;
};

process.exitCode = await main(process.argv.slice(2));
