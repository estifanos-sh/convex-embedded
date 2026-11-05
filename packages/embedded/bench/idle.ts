import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { CatchUp, Watch } from "../../../docs/spec/sync/pages.yaml";
import type { Idle, Own, Scope } from "../../../docs/spec/sync/status.yaml";

const seed = makeFunctionReference<"mutation">("watch:seed");
const bump = makeFunctionReference<"mutation">("watch:bump");
const window = makeFunctionReference<"query">("watch:window");
const late = makeFunctionReference<"query">("local/lates:one");

const ROWS = 4;
const LIST = 200;
const BODY = 64;

type Json = Record<string, unknown>;
type Session = { session: { hasInflightRequests: boolean } };

class Reads {
  readonly #unanswered = new Set<number>();
  #waiters: { readonly done: () => boolean; readonly resolve: () => void }[] = [];
  count = 0;
  answered = 0;

  readonly sent = (text: string): void => {
    const frame = JSON.parse(text) as Json;
    if (frame.type !== "ModifyQuerySet" || !Array.isArray(frame.modifications)) return;
    for (const change of frame.modifications as Json[])
      if (change.type === "Add" && JSON.stringify(change.args).includes('"kind":"rows"')) {
        this.#unanswered.add(Number(change.queryId));
        this.count += 1;
      }
    this.#wake();
  };

  readonly received = (text: string): void => {
    const frame = JSON.parse(text) as Json;
    if (frame.type !== "Transition" || !Array.isArray(frame.modifications)) return;
    for (const change of frame.modifications as Json[])
      if (change.type !== "QueryRemoved" && this.#unanswered.delete(Number(change.queryId)))
        this.answered += 1;
    this.#wake();
  };

  first(): Promise<void> {
    return this.#until(() => this.count > 0);
  }

  drained(): Promise<void> {
    return this.#until(() => this.#unanswered.size === 0);
  }

  #until(done: () => boolean): Promise<void> {
    if (done()) return Promise.resolve();
    return new Promise((resolve) => this.#waiters.push({ done, resolve }));
  }

  #wake(): void {
    this.#waiters = this.#waiters.filter(({ done, resolve }) => {
      if (done()) resolve();
      return !done();
    });
  }
}

/**
 * The `idle` product check: {@link Idle}, replication `online` is
 * `idle` only while nothing is queued, in flight or owed, and it gets there on its own events
 * (Principle 3).
 *
 * 0. `empty`: a fresh store, signed out and holding no query, must reach `online` and `idle`.
 * 1. `rows`: one device watches a page of `ROWS` rows while the deployment rewrites one row
 *    `scale` / 10 times (at least 5), the device waiting for each change to show. Each change
 *    lands from the page's standing read's own answer ({@link Watch}), which owes nothing more:
 *    its subscribing again is off the change's path, so `idle` after each change finds that
 *    `rows` read sent and no request of the session in flight, and every one ends answered.
 * 2. `caught`: {@link CatchUp}, {@link Scope}, a store reopened holding a page whose row changed
 *    while it was closed. Its watch's first answer is owed, so `idle` must find it answered and
 *    the changed row in the store.
 * 3. `open`: {@link Own}, a fresh device's read-only open of a `LIST`-row list. The protocol's
 *    own page, snapshot and identity requests are never the app's mutations, so no connection state
 *    the open reports holds a request in flight.
 *
 * Counted: the replication states the empty store reported until it went idle; per change, whether
 * its `rows` read had gone when `idle` resolved and whether the session still had a request in
 * flight then; the reads sent and answered once the last change's landed; on the reopen, whether
 * the first read was answered and a call read the changed row when `idle` resolved. Waits are bounded by
 * `EMBEDDED_CHECKS_SETTLE_MS` as a hang guard.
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

    stage = "rows";
    const hosted = new ConvexHttpClient(url);
    await hosted.mutation(seed, { run, count: ROWS, bytes: BODY });
    const tally = new Reads();
    const device = new Replica(join(stores, `idle-${run}-rows`, "store.db"), url, {
      taps: tally,
    });
    await device.open(true);
    const args = { run, lo: 0, hi: ROWS };
    const stop = device.watch(window, args, () => {});
    await device.until(window, args, (answer) => (answer as unknown[]).length === ROWS);
    await settles(device.idle());
    const changes = Math.max(5, Math.floor(scale / 10));
    const early = { unsent: 0, inflight: 0, stalled: 0 };
    for (let change = 0; change < changes; change += 1) {
      const body = `changed:${change}:`.padEnd(BODY, "y");
      const before = tally.count;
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
      if (tally.count === before) early.unsent += 1;
      if ((device.state() as Session).session.hasInflightRequests) early.inflight += 1;
    }
    const drained = await settles(tally.drained());
    stop();
    const { count: sent, answered } = tally;
    await device.destroy();
    if (early.unsent > 0)
      failures.push(
        `rows: idle resolved ${early.unsent} of ${changes} times before its read was subscribed again`,
      );
    if (!drained)
      failures.push(`rows: ${answered} of ${sent} reads subscribed again were answered`);
    if (early.inflight > 0)
      failures.push(
        `rows: idle resolved ${early.inflight} of ${changes} times with a session request in flight`,
      );
    if (early.stalled > 0)
      failures.push(`rows: idle never came ${early.stalled} of ${changes} times`);

    stage = "caught";
    const caughtPath = join(stores, `idle-${run}-caught`, "store.db");
    const caughtArgs = { run: `${run}-caught`, lo: 0, hi: ROWS };
    await hosted.mutation(seed, { run: caughtArgs.run, count: ROWS, bytes: BODY });
    const first = new Replica(caughtPath, url);
    await first.open(true);
    await first.hold(window, caughtArgs, (answer: unknown[]) => answer.length === ROWS);
    await settles(first.idle());
    await first.close();
    const caughtBody = "caught:".padEnd(BODY, "y");
    await hosted.mutation(bump, { run: caughtArgs.run, n: 0, body: caughtBody });
    const reads = new Reads();
    const reopened = new Replica(caughtPath, url, { taps: reads });
    await reopened.open(true);
    const catching = reads.first();
    const caughtStop = reopened.watch(window, caughtArgs, () => {});
    const asked = await settles(catching);
    // A reply on the status's port puts the turn that sent the read in; the taps cross a port of
    // their own, which `frames` flushes.
    await reopened.query(late, { n: -1 });
    const caughtIdle = await settles(reopened.idle());
    await reopened.frames();
    const caught = { sent: reads.count, answered: reads.answered, shown: false };
    caught.shown = (
      (await reopened.query(window, caughtArgs)) as Array<{ n: number; body: string }>
    ).some((row) => row.n === 0 && row.body === caughtBody);
    caughtStop();
    await reopened.destroy();
    if (!asked) failures.push("caught: the reopened store's watch sent no rows read");
    if (!caughtIdle) failures.push("caught: idle never came on the reopened store");
    if (caught.answered === 0)
      failures.push("caught: idle resolved with the reopened page's first read unanswered");
    if (!caught.shown) failures.push("caught: idle resolved with the changed row not in the store");

    stage = "open";
    await hosted.mutation(seed, { run: `${run}-open`, count: LIST, bytes: BODY });
    const reader = new Replica(join(stores, `idle-${run}-open`, "store.db"), url);
    await reader.open(true);
    let seen = 0;
    let inflight = 0;
    let oldest = 0;
    let finished = false;
    void reader.reach((state) => {
      seen += 1;
      if (state.session.hasInflightRequests) inflight += 1;
      if (state.session.timeOfOldestInflightRequest !== null) oldest += 1;
      return finished;
    });
    const readArgs = { run: `${run}-open`, lo: 0, hi: LIST };
    const readStop = reader.watch(window, readArgs, () => {});
    await reader.until(window, readArgs, (answer) => (answer as unknown[]).length === LIST);
    await settles(reader.idle());
    finished = true;
    readStop();
    await reader.destroy();
    if (inflight > 0 || oldest > 0)
      failures.push(
        `open: ${inflight} of ${seen} connection states held a request in flight (${oldest} with an oldest request) during a read-only open of ${LIST} rows`,
      );

    clearTimeout(guard);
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
      empty: { idle: emptyIdle, seen },
      fetches: { changes, sent, answered, ...early },
      caught,
      open: { rows: LIST, states: seen, inflight, oldest },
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
