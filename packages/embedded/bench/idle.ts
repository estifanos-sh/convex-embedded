import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";

const seed = makeFunctionReference<"mutation">("watch:seed");
const bump = makeFunctionReference<"mutation">("watch:bump");
const window = makeFunctionReference<"query">("watch:window");

const ROWS = 4;
const BODY = 64;

type Json = Record<string, unknown>;
type Session = { session: { hasInflightRequests: boolean } };

/**
 * The `idle` product check: docs/laws/settlement.md (connection status), replication `online` is
 * `idle` only while nothing is queued, in flight or owed, and it gets there on its own events
 * (Principle 3).
 *
 * 0. `empty`: a fresh store, signed out and holding no query, must reach `online` and `idle`.
 * 1. `ack`: one device watches a page of `ROWS` rows while the deployment rewrites one row
 *    `scale` / 10 times (at least 5), the device waiting for each change to show. Each change
 *    owes the deployment an `embedded:page` `ack`, and docs/laws/pages.md holds the page until the
 *    `ack` is answered and the watch has answered again after it, so `idle` after each change must
 *    find the change's `ack` sent and answered and no request of the session in flight.
 *
 * Counted: the replication states the empty store reported until it went idle; per change, the
 * `ack`s sent and answered when `idle` resolved, whether the change's `ack` had gone, and whether the session still had a request in
 * flight then. Waits are bounded by `EMBEDDED_CHECKS_SETTLE_MS` as a hang guard.
 */
export class IdleCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "idle");
    let stage = "empty";
    const guard = setTimeout(
      () => verdict.fail(`the idle check stalled past its guard at ${stage}`),
      guardMs,
    );
    const failures: string[] = [];
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    const settles = (waited: Promise<void>) =>
      Promise.race([
        waited.then(() => true),
        new Promise<boolean>((resolve) => setTimeout(() => resolve(false), settleMs)),
      ]);

    const empty = new Replica(join(stores, `idle-${run}-empty`, "store.db"), url);
    await empty.open(true);
    let states = 0;
    const emptyIdle = await settles(
      empty.replication((state) => {
        states += 1;
        return state.status === "online" && state.sync === "idle";
      }),
    );
    if (!emptyIdle)
      failures.push(
        `empty: the fresh store never went idle after ${states} replication states, last ${JSON.stringify(empty.state())}`,
      );
    await empty.destroy();

    stage = "ack";
    const hosted = new ConvexHttpClient(url);
    await hosted.mutation(seed, { run, count: ROWS, bytes: BODY });
    const acks = new Set<number>();
    let sent = 0;
    let answered = 0;
    const device = new Replica(join(stores, `idle-${run}-ack`, "store.db"), url, {
      taps: {
        sent: (text) => {
          const frame = JSON.parse(text) as Json;
          if (frame.type !== "Mutation" || !JSON.stringify(frame.args).includes('"kind":"ack"'))
            return;
          acks.add(Number(frame.requestId));
          sent += 1;
        },
        received: (text) => {
          const frame = JSON.parse(text) as Json;
          if (frame.type === "MutationResponse" && acks.delete(Number(frame.requestId)))
            answered += 1;
        },
      },
    });
    await device.open(true);
    const args = { run, lo: 0, hi: ROWS };
    const stop = device.watch(window, args, () => {});
    await device.until(window, args, (answer) => (answer as unknown[]).length === ROWS);
    await settles(device.idle());
    const changes = Math.max(5, Math.floor(scale / 10));
    const early = { unsent: 0, unanswered: 0, inflight: 0, stalled: 0 };
    for (let change = 0; change < changes; change += 1) {
      const body = `changed:${change}:`.padEnd(BODY, "y");
      const before = sent;
      await hosted.mutation(bump, { run, n: 0, body });
      await device.until(window, args, (answer) =>
        (answer as Array<{ n: number; body: string }>).some(
          (row) => row.n === 0 && row.body === body,
        ),
      );
      if (!(await settles(device.idle()))) {
        early.stalled += 1;
        continue;
      }
      if (sent === before) early.unsent += 1;
      if (sent !== answered) early.unanswered += 1;
      if ((device.state() as Session).session.hasInflightRequests) early.inflight += 1;
    }
    stop();
    await device.destroy();
    clearTimeout(guard);
    if (early.unsent > 0)
      failures.push(
        `ack: idle resolved ${early.unsent} of ${changes} times before its ack was sent`,
      );
    if (early.unanswered > 0)
      failures.push(
        `ack: idle resolved ${early.unanswered} of ${changes} times with an ack unanswered`,
      );
    if (early.inflight > 0)
      failures.push(
        `ack: idle resolved ${early.inflight} of ${changes} times with a session request in flight`,
      );
    if (early.stalled > 0)
      failures.push(`ack: idle never came ${early.stalled} of ${changes} times`);

    for (const failure of failures) console.error(`idle: ${failure}`);
    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "idle",
      phase: "once",
      ops: changes,
      ms: performance.now() - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: "node",
      rows: [row],
      scale,
      empty: { idle: emptyIdle, states },
      ack: { changes, sent, answered, ...early },
      check: { pass: failures.length === 0, failures },
    };
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.idle.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
