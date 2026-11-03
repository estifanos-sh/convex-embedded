import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Events, Unknown } from "../../../docs/spec/storage/end.md";

const seed = makeFunctionReference<"mutation">("watch:seed");
const bump = makeFunctionReference<"mutation">("watch:bump");
const window = makeFunctionReference<"query">("watch:window");

const ROWS = 4;
const BODY = 64;

/** What an outcome answered: the typed code of its error, or what it was instead. */
type Outcome =
  | { kind: "code"; code: string }
  | { kind: "untyped"; error: string }
  | { kind: "hung" };

/**
 * The `ended` product check: {@link Events}, and
 * every wait on it ends when that event arrives (Principle 3) with a typed code (Principle 8). One
 * Node device holds `WATCHES` watches of the deployment's rows, each answered, and then every turn
 * of its store thread's host loop throws (the bench's `fault.ts`, which shipped code never
 * reaches), the next one under a mutation the device runs.
 *
 * Every watch must answer a typed error, the mutation must reject `EMBEDDED_COMMIT_INDETERMINATE`,
 * since it may have committed ({@link Unknown}), the client's local
 * connection must read `failed` with a typed code, a query and a watch asked after the end must
 * answer typed at once, and the client must close. Each wait is bounded by
 * `EMBEDDED_CHECKS_SETTLE_MS` as a hang guard: a wait that reaches it is a hang, reported red.
 */
export class EndedCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "ended");
    let stage = "open";
    const guard = setTimeout(
      () => verdict.fail(`the ended check stalled past its guard at ${stage}`),
      guardMs,
    );
    const failures: string[] = [];
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    const watches = Math.max(4, Math.min(64, Math.floor(scale / 10)));
    const bounded = <T>(waited: Promise<T>) =>
      Promise.race([
        waited,
        new Promise<"hung">((resolve) => setTimeout(() => resolve("hung"), settleMs)),
      ]);
    const outcome = (error: unknown): Outcome => {
      const code: unknown = Reflect.get(Object(error), "code");
      return typeof code === "string" && code.startsWith("EMBEDDED_")
        ? { kind: "code", code }
        : { kind: "untyped", error: String(error).slice(0, 300) };
    };
    const settled = async (waited: Promise<unknown>): Promise<Outcome | { kind: "answered" }> => {
      const answer = await bounded(
        waited.then(
          () => ({ kind: "answered" }) as const,
          (error: unknown) => outcome(error),
        ),
      );
      return answer === "hung" ? { kind: "hung" } : answer;
    };

    const hosted = new ConvexHttpClient(url);
    await hosted.mutation(seed, { run, count: watches * ROWS, bytes: BODY });
    const device = new Replica(join(stores, `ended-${run}`, "store.db"), url);
    await device.open(true);

    stage = "watches";
    const held = Array.from({ length: watches }, (_, index) => {
      let answered!: () => void;
      let ended!: (outcome: Outcome) => void;
      const watch = {
        answered: new Promise<void>((resolve) => (answered = resolve)),
        ended: new Promise<Outcome>((resolve) => (ended = resolve)),
        errors: 0,
        stop: () => {},
      };
      const args = { run, lo: index * ROWS, hi: (index + 1) * ROWS };
      watch.stop = device.watch(
        window,
        args,
        (answer: unknown[]) => {
          if (answer.length === ROWS) answered();
        },
        (error) => {
          watch.errors += 1;
          ended(outcome(error));
        },
      );
      return watch;
    });
    const loaded = await bounded(Promise.all(held.map((watch) => watch.answered)));
    if (loaded === "hung") failures.push(`watches: not all ${watches} answered their rows`);

    stage = "fault";
    await device.fail();
    const ending = performance.now();
    const mutation = await settled(device.mutation(bump, { run, n: 0, body: "ended" }));
    const ends = await Promise.all(
      held.map(async (watch) => {
        const ended = await bounded(watch.ended);
        return ended === "hung" ? ({ kind: "hung" } as const) : ended;
      }),
    );
    const endedMs = performance.now() - ending;
    const typed = ends.filter((end) => end.kind === "code").length;
    const hung = ends.filter((end) => end.kind === "hung").length;
    const codes = [...new Set(ends.flatMap((end) => (end.kind === "code" ? [end.code] : [])))];
    if (mutation.kind !== "code" || mutation.code !== "EMBEDDED_COMMIT_INDETERMINATE")
      failures.push(
        `mutation: answered ${JSON.stringify(mutation)} in place of EMBEDDED_COMMIT_INDETERMINATE`,
      );
    if (typed !== watches)
      failures.push(
        `watches: ${typed} of ${watches} answered a typed error, ${hung} hung, ${watches - typed - hung} untyped`,
      );
    const repeated = held.filter((watch) => watch.errors > 1).length;
    const local = (device.state() as { local: { status: string; error?: { code: string } } }).local;
    if (local.status !== "failed" || local.error?.code?.startsWith("EMBEDDED_") !== true)
      failures.push(`connection: local reads ${JSON.stringify(local)} in place of a typed failed`);

    stage = "after";
    const query = await settled(device.query(window, { run, lo: 0, hi: ROWS }));
    if (query.kind !== "code")
      failures.push(`after: a query answered ${JSON.stringify(query)} in place of a typed error`);
    let late!: (outcome: Outcome) => void;
    const lateEnded = new Promise<Outcome>((resolve) => (late = resolve));
    const lateStop = device.watch(
      window,
      { run, lo: ROWS, hi: 2 * ROWS },
      () => {},
      (error) => late(outcome(error)),
    );
    const lateWatch = await bounded(lateEnded);
    if (lateWatch === "hung" || lateWatch.kind !== "code")
      failures.push(
        `after: a watch answered ${JSON.stringify(lateWatch)} in place of a typed error`,
      );
    lateStop();
    for (const watch of held) watch.stop();

    stage = "close";
    const closed = await settled(device.close());
    if (closed.kind === "hung") failures.push("close: the client never closed");
    clearTimeout(guard);

    for (const failure of failures) console.error(`ended: ${failure}`);
    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "ended",
      phase: "once",
      ops: watches,
      ms: performance.now() - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: "node",
      rows: [row],
      scale,
      watches,
      ended: { typed, hung, codes, repeated, ms: endedMs },
      mutation,
      local,
      after: { query, watch: lateWatch },
      closed,
      check: { pass: failures.length === 0, failures },
    };
    console.log(`ended: ${JSON.stringify(report.ended)} mutation ${JSON.stringify(mutation)}`);
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.ended.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
