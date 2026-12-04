import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { EmbeddedError } from "../src/lib/error";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { StoreRefused } from "../../../docs/spec/queries/watches.yaml";
import type { States } from "../../../docs/spec/sync/status.yaml";

const seed = makeFunctionReference<"mutation">("refused:seed");
const set = makeFunctionReference<"mutation">("refused:set");
const rows = makeFunctionReference<"query">("refused:rows");

type Json = Record<string, unknown>;
type Row = { n: number; body: string };

/**
 * The `refused` product check: {@link StoreRefused} (a page the store refuses) and Principle 3 on
 * one device. No value a deployment holds makes the store refuse a page (it keys every value
 * Convex indexes), so the bench's tamper (`linear/tamper.ts`) breaks each page answer the device
 * receives while armed (its first changed row carried twice), which the store refuses as the
 * protocol-integrity failure it is: the page's rows land on no re-read, so what is left is the
 * answer.
 *
 * 1. `refusal`: armed, the deployment rewrites a row's body: the store's refusal reaches the watch
 *    once, with its code, after exactly one whole re-read, and the watch answers no rows (no
 *    stand-in) until the cause is gone.
 * 2. `idle`: the device writes `operations` rows of its own, each settled, outside the page's
 *    reads: no page read goes out, for nothing the page answers changed, but the one whole read a
 *    reconnect makes of a refused page ({@link StoreRefused}).
 * 3. `change`: the deployment rewrites another row's body, a real change of the page: exactly one
 *    whole re-read, refused again and reported no second time.
 * 4. `fixed`: disarmed, the deployment rewrites the first row's body again: one whole re-read, and
 *    the page answers, with the change made while it was refused ({@link States}).
 * 5. `unread`: the tamper inverts a fingerprint of each `rows` answer, naming a row the device
 *    does not hold, and the deployment rewrites a third row's body: one whole re-read, which carries no
 *    fingerprints, and the page answers the change with no refusal reported.
 *
 * In every stage each `Connect` the device sends is counted, and the next page read after each is
 * the reconnect's, counted apart (`evented`), never as a read with no event.
 */
export class RefusedCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, operations, out, stores, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "refused");
    const guard = setTimeout(
      () =>
        verdict.fail(
          `the refused check stalled past its guard at ${phase}: ${answers.length} answers, ${errors.length} errors, ${reads} reads, ${JSON.stringify(device.state())}`,
        ),
      guardMs,
    );
    let phase = "seed";
    const codes: (string | undefined)[] = [];
    let errors: string[] = [];
    let answers: Row[][] = [];
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    await hosted.mutation(seed, { run, count: scale });
    let reads = 0;
    let connects = 0;
    let evented = 0;
    /** Reconnects whose whole read of the refused page has not gone out yet. */
    let owed = 0;
    let read = (): void => {};
    const device = new Replica(join(stores, `refused-${run}.db`), url, {
      taps: {
        sent: (text) => {
          const frame = JSON.parse(text) as Json;
          if (frame.type === "Connect") {
            connects += 1;
            owed += 1;
          }
          if (frame.type !== "ModifyQuerySet") return;
          for (const change of (frame.modifications as Json[]) ?? []) {
            if (change.type !== "Add" || change.udfPath !== "embedded:pull") continue;
            const [first] = (change.args as Json[] | undefined) ?? [];
            const request = first?.request as Json | undefined;
            if (request?.kind !== "open" && request?.kind !== "rerun") continue;
            if (owed > 0) {
              owed -= 1;
              evented += 1;
            } else {
              reads += 1;
              read();
            }
          }
        },
      },
    });
    await device.open(true);
    const args = { run };
    let refused = (): void => {};
    const refusal = new Promise<void>((resolve) => (refused = resolve));
    let held = false;
    const stop = device.watch<Row[]>(
      rows,
      args,
      (answer) => {
        answers.push(answer);
        if (answer.some((row) => row.n === 0 && row.body === "tampered")) {
          held = true;
          refused();
        }
      },
      (error) => {
        errors.push(String(error).slice(0, 300));
        codes.push(error instanceof EmbeddedError ? error.code : undefined);
        refused();
      },
    );
    await device.until<Row[]>(rows, args, (answer) => answer.length === scale);
    await device.idle();

    reads = 0;
    connects = 0;
    evented = 0;
    owed = 0;
    answers = [];
    errors = [];
    phase = "refusal";
    await device.tamper("rows");
    await hosted.mutation(set, { run, n: 0, body: "tampered" });
    await refusal;
    if (held) {
      clearTimeout(guard);
      await device.close();
      verdict.fail("the device's store held a tampered page: no refusal to check");
      return;
    }
    const readsToRefusal = reads;
    const reconnectsToRefusal = connects;
    const errorsAtRefusal = errors.length;
    const [code] = codes;

    reads = 0;
    connects = 0;
    owed = 0;
    evented = 0;
    phase = "idle";
    const side = `${run}:side`;
    for (let n = 0; n < operations; n += 1) {
      await device.mutation(seed, { run: side, count: 1, from: n });
      await device.idle();
    }
    const readsWhileIdle = reads;
    const reconnectsWhileIdle = connects;
    const eventedWhileIdle = evented;

    reads = 0;
    connects = 0;
    owed = 0;
    phase = "change";
    const changed = new Promise<void>((resolve) => (read = resolve));
    await hosted.mutation(set, { run, n: 1, body: "changed" });
    await changed;
    // The re-read refused again holds the store's diagnostic until the next turn, so replication
    // reads `error` once it is done, never `idle`.
    await device.replication((state) => state.status === "error");
    const readsAfterChange = reads;
    const reconnectsAfterChange = connects;
    const errorsAfterChange = errors.length;
    const standIns = answers.length;

    reads = 0;
    connects = 0;
    owed = 0;
    read = () => {};
    phase = "fixed";
    const tampered = await device.tamper(null);
    await hosted.mutation(set, { run, n: 0, body: "fixed" });
    const fixed = await device.until<Row[]>(
      rows,
      args,
      (answer) =>
        answer.length === scale && answer.some((row) => row.n === 0 && row.body === "fixed"),
    );
    await device.idle();
    const readsAfterFix = reads;
    const reconnectsAfterFix = connects;
    const changedLanded = fixed.some((row) => row.n === 1 && row.body === "changed");

    reads = 0;
    connects = 0;
    owed = 0;
    phase = "unread";
    const errorsBeforeUnread = errors.length;
    const tamperedBeforeUnread = await device.tamper("prints");
    await hosted.mutation(set, { run, n: 2, body: "unread" });
    await device.until<Row[]>(
      rows,
      args,
      (answer) =>
        answer.length === scale && answer.some((row) => row.n === 2 && row.body === "unread"),
    );
    await device.idle();
    const readsAfterUnread = reads;
    const reconnectsAfterUnread = connects;
    const errorsAfterUnread = errors.length - errorsBeforeUnread;
    const unreadTampered = (await device.tamper(null)) - tamperedBeforeUnread;
    stop();
    await device.close();
    clearTimeout(guard);

    const failures = [
      ...(errorsAtRefusal === 1 && errorsAfterChange === 1
        ? []
        : [
            `the refusal surfaced ${errorsAtRefusal} times, then ${errorsAfterChange} after a change, not once`,
          ]),
      ...(code === undefined ? [`the refusal carried no code: ${errors[0]}`] : []),
      ...(readsToRefusal === 1
        ? []
        : [`the refused page was read ${readsToRefusal} times before its refusal, not once`]),
      ...(standIns === 0 ? [] : [`the refused page answered ${standIns} stand-ins`]),
      ...(readsWhileIdle === 0
        ? []
        : [
            `a refused page was read ${readsWhileIdle} times with no event (${reconnectsWhileIdle} reconnects, ${eventedWhileIdle} reads after one)`,
          ]),
      ...(reconnectsWhileIdle === 0
        ? []
        : [`the device reconnected ${reconnectsWhileIdle} times while idle with a refused page`]),
      ...(readsAfterChange === 1
        ? []
        : [`a refused page was read ${readsAfterChange} times after a change, not once`]),
      ...(readsAfterFix === 1 ? [] : [`the fixed page was read ${readsAfterFix} times, not once`]),
      ...(changedLanded ? [] : ["the fixed page lacks the change made while it was refused"]),
      ...(unreadTampered > 0 ? [] : ["no rows answer carried a fingerprint to invert"]),
      ...(readsAfterUnread === 1
        ? []
        : [`a desynced rows answer was read whole ${readsAfterUnread} times, not once`]),
      ...(errorsAfterUnread === 0
        ? []
        : [`a desynced rows answer surfaced ${errorsAfterUnread} refusals`]),
    ];
    const report = {
      browser: "node",
      rows: [],
      scale,
      code,
      error: errors[0],
      tampered,
      readsToRefusal,
      reconnectsToRefusal,
      errorsAtRefusal,
      idleWrites: operations,
      readsWhileIdle,
      reconnectsWhileIdle,
      eventedWhileIdle,
      readsAfterChange,
      reconnectsAfterChange,
      errorsAfterChange,
      standIns,
      readsAfterFix,
      reconnectsAfterFix,
      unreadTampered,
      readsAfterUnread,
      reconnectsAfterUnread,
      errorsAfterUnread,
      check: { pass: failures.length === 0, failures },
    };
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.refused.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, JSON.stringify(report, null, 2));
    }
    console.log(`check refused: ${JSON.stringify(report)}`);
    if (failures.length > 0) {
      console.error(`check refused: ${failures.join("; ")}`);
      process.exitCode = 1;
    }
  }
}
