import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { SignIn } from "../../../demos/notes/lib/signin";
import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";

const enroll = makeFunctionReference<"mutation">("signin:enroll");
const read = makeFunctionReference<"query">("signin:read");
const window = makeFunctionReference<"query">("watch:window");

type Caller = { subject: string; row: { _id: string } | null } | null;

/**
 * The `signin` product check: docs/laws/pages.md and Principle 4 for a row the device never held,
 * read online by a query call and by a watch, as an application reads its caller right after a
 * sign-in. One device on the addon opens online signed out; then the deployment's
 * sign-in (`linear/convex/signin.ts`, `enroll`) inserts a row the device holds no page of.
 *
 * 0. `empty`: the fresh store, signed out and holding no query, must go idle (Principle 3): with
 *    nothing outstanding the replication state reaches `online` and `idle` on its own events.
 * 1. `fresh`: signed out, the device's `query` of the row's window must answer the deployment's
 *    row, never the empty store.
 * 2. `signin`: the device `setAuth`s a token whose subject is that row's id (its partition is new
 *    and empty), opens a watch of `signin:read` and, once `onChange` admits the identity, runs the
 *    same query as a call. Every answer must hold the row: an answer naming the identity with no
 *    row, or no identity, is a stand-in the deployment's copy later replaces.
 *
 * Counted: the replication states the `empty` store reported until it went idle, the rows the
 * `fresh` call answered, the watch's answers by kind, and whether the call after the sign-in held
 * the row. Waits are bounded by `EMBEDDED_CHECKS_SETTLE_MS` as a hang guard.
 */
export class SigninCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "signin");
    let stage = "open";
    const guard = setTimeout(
      () => verdict.fail(`the signin check stalled past its guard at ${stage}`),
      guardMs,
    );
    const failures: string[] = [];
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const device = new Replica(join(stores, `signin-${run}`, "store.db"), url);
    await device.open(true);
    stage = "empty";
    let states = 0;
    const idle = await Promise.race([
      device
        .replication((state) => {
          states += 1;
          return state.status === "online" && state.sync === "idle";
        })
        .then(() => true),
      new Promise<boolean>((resolve) => setTimeout(() => resolve(false), settleMs)),
    ]);
    const reported = states;
    if (!idle)
      failures.push(
        `empty: the fresh store never went idle after ${reported} replication states, last ${JSON.stringify(device.state())}`,
      );
    stage = "enroll";
    const subject = String(await hosted.mutation(enroll, { run }));

    stage = "fresh";
    const fresh = (await device.query(window, { run, lo: 0, hi: 1 })) as unknown[];
    if (fresh.length !== 1)
      failures.push(`fresh: the query call answered ${fresh.length} of the deployment's 1 row`);

    stage = "signin";
    const answers = { held: 0, missing: 0, signedOut: 0 };
    let landed: () => void = () => {};
    const holds = new Promise<boolean>((resolve) => {
      landed = () => resolve(true);
      setTimeout(() => resolve(false), settleMs);
    });
    const admitted = new Promise<boolean>((resolve) => {
      device.auth(
        async () => await new SignIn(subject).token(performance.timeOrigin + performance.now()),
        resolve,
      );
    });
    const stop = device.watch<Caller>(read, {}, (answer) => {
      if (answer === null) answers.signedOut += 1;
      else if (answer.row === null) answers.missing += 1;
      else {
        answers.held += 1;
        landed();
      }
    });
    let called: Caller | undefined;
    const signedIn = await admitted;
    stage = "called";
    if (signedIn) called = (await device.query(read, {})) as Caller;
    else failures.push("signin: the deployment did not admit the token");
    stage = "watched";
    const held = await holds;
    stop();
    if (called?.row == null)
      failures.push(`signin: the query call after the sign-in answered ${JSON.stringify(called)}`);
    if (!held) failures.push(`signin: the watch never answered the row within ${settleMs} ms`);
    if (answers.missing > 0 || answers.signedOut > 0)
      failures.push(
        `signin: the watch answered ${answers.missing} stand-ins with no row and ${answers.signedOut} signed out`,
      );
    await device.destroy();
    clearTimeout(guard);

    for (const failure of failures) console.error(`signin: ${failure}`);
    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "signin",
      phase: "once",
      ops: 1,
      ms: performance.now() - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: "node",
      rows: [row],
      scale,
      empty: { idle, states: reported },
      freshRows: fresh.length,
      watchAnswers: answers,
      calledRow: called?.row != null,
      check: { pass: failures.length === 0, failures },
    };
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.signin.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
