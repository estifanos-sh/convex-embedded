import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { makeFunctionReference } from "convex/server";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";

const seed = makeFunctionReference<"mutation">("watch:seed");
const window = makeFunctionReference<"query">("watch:window");

/** The rows the device's one write inserts: its push takes the deployment a while to run. */
const ROWS = 2000;
const BODY = 16;

/**
 * The `reread` product check: docs/laws/pages.md (no answer older than the device's settled
 * write replaces it) and Principle 4. One Node device, registered with the deployment, inserts
 * `ROWS` rows in one write and calls a query of its first: the call answers the device's own row
 * while the write is pending, and the open the call made reads the deployment before the write
 * reaches it. The deployment runs a session's mutations in order, so the push settles before the
 * open's hold is answered and the hold before the page's close: the device's network is cut as
 * that close is sent, so the page the store holds is never closed. Every later call must answer
 * the row: offline, in the store reopened offline, and once it is online again. Then a watch
 * held from before a second such write must never drop the row once it showed it.
 *
 * Each wait is bounded by `EMBEDDED_CHECKS_SETTLE_MS` as a hang guard. It writes
 * `PREFIX.backend.SCALE.reread.json` and exits 1 when red.
 */
export class RereadCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "reread");
    let stage = "open";
    const guard = setTimeout(
      () => verdict.fail(`the reread check stalled past its guard at ${stage}`),
      guardMs,
    );
    const failures: string[] = [];
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    const path = join(stores, `reread-${run}`, "store.db");
    const args = { run, lo: 0, hi: 1 };
    const answers: Record<string, number> = {};
    const bounded = <T>(waited: Promise<T>, what: string): Promise<T | undefined> =>
      Promise.race([
        waited,
        new Promise<undefined>((resolve) =>
          setTimeout(() => {
            failures.push(`${what}: did not settle within ${settleMs} ms`);
            resolve(undefined);
          }, settleMs),
        ),
      ]);
    const read = async (device: Replica, what: string): Promise<void> => {
      stage = what;
      const answer = await bounded(device.query(window, args), what);
      const rows = Array.isArray(answer) ? answer.length : -1;
      answers[what] = rows;
      if (rows !== 1) failures.push(`${what}: the query answered ${rows} rows of the 1 held`);
    };

    let closing!: () => void;
    const closed = new Promise<void>((resolve) => (closing = resolve));
    /** Where the write stands as the deployment answers: the open must read before it lands. */
    const order = { writing: false, settled: false, readBefore: false };
    const device = new Replica(path, url, {
      taps: {
        sent: (text) => {
          if (text.includes('"kind":"close"')) closing();
        },
        received: (text) => {
          if (!order.writing) return;
          if (text.includes('"type":"MutationResponse"') && text.includes('"inserts"'))
            order.settled = true;
          else if (!order.settled && text.includes('"members":[],"merge":[],"pageId":""'))
            order.readBefore = true;
        },
      },
    });
    await device.open(true);
    stage = "write";
    await device.mutation(seed, { run: `${run}-warm`, count: 1, bytes: BODY });
    await bounded(device.idle(), "registered");
    order.writing = true;
    await device.mutation(seed, { run, count: ROWS, bytes: BODY });
    await read(device, "pending");
    await bounded(closed, "the close");
    device.network.cut();
    await bounded(
      device.replication(({ status }) => status !== "online"),
      "the network down",
    );
    if (!order.readBefore)
      failures.push("order: the open did not read the deployment before the write reached it");
    await read(device, "offline");
    await device.close();

    const reopened = new Replica(path, url, { down: true });
    await reopened.open(true);
    await read(reopened, "reopened offline");
    reopened.network.raise();
    await read(reopened, "reopened online");

    stage = "watched";
    const watched = { run: `${run}-watched`, lo: 0, hi: 1 };
    const shown: number[] = [];
    const stop = reopened.watch<unknown[]>(window, watched, (answer) => shown.push(answer.length));
    await bounded(
      reopened.until<unknown[]>(window, watched, () => true),
      "the watch's answer",
    );
    await reopened.mutation(seed, { run: watched.run, count: ROWS, bytes: BODY });
    await bounded(reopened.idle(), "the watched write settled");
    await bounded(
      reopened.until<unknown[]>(window, watched, (answer) => answer.length === 1),
      "the watched row",
    );
    stop();
    const appeared = shown.indexOf(1);
    if (appeared >= 0 && shown.slice(appeared).includes(0))
      failures.push(
        `watched: the row left the watch's answers after it showed: ${shown.join(",")}`,
      );
    console.log(`reread watched: ${shown.join(",")}`);
    await reopened.close();
    clearTimeout(guard);

    for (const failure of failures) console.error(`reread: ${failure}`);
    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "reread",
      phase: "once",
      ops: Object.keys(answers).length,
      ms: performance.now() - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: "node",
      rows: [row],
      scale,
      answers,
      order,
      check: { pass: failures.length === 0, failures },
    };
    console.log(`reread: ${JSON.stringify(answers)}`);
    if (out !== undefined) {
      const at = `${out}.backend.${scale}.reread.json`;
      mkdirSync(dirname(at), { recursive: true });
      writeFileSync(at, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
