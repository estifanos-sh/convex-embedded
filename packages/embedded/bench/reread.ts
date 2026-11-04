import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import { Hop } from "./reload";
import { record } from "./runner/json.ts";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Settled } from "../../../docs/spec/queries/watches.yaml";
import type { Held, Watch } from "../../../docs/spec/sync/pages.yaml";
import type { Scope } from "../../../docs/spec/sync/status.yaml";

const seed = makeFunctionReference<"mutation">("watch:seed");
const window = makeFunctionReference<"query">("watch:window");
const late = makeFunctionReference<"query">("local/lates:one");

/** The rows the device's one write inserts: its push takes the deployment a while to run. */
const ROWS = 2000;
const BODY = 16;
/** What the `landed` hop delays each frame the deployment sends by, so the store closes behind a read. */
const LAG = 50;

/**
 * The `reread` product check: {@link Settled} (no answer older than the device's settled
 * write replaces it) and Principle 4. One Node device, registered with the deployment, inserts
 * `ROWS` rows in one write and watches and calls a query of its first, holding it as an application
 * showing it does ({@link Held}): the call answers the device's own row while the write is pending,
 * and the open the watch made reads the deployment before the write reaches it. The device's
 * network is cut once the call settles. Every later call must answer the row: offline, in the
 * store reopened offline, and once it is online again. Then a watch held from
 * before a second such write must never drop the row once it showed it. Then `landed`: a store
 * closed as its open's read answered shows the rows offline and, online, reads no page again and
 * receives no row body twice.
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
    const bounded = async <T>(waited: Promise<T>, what: string): Promise<T | undefined> => {
      let timer: ReturnType<typeof setTimeout> | undefined;
      const answer = await Promise.race([
        waited,
        new Promise<undefined>((resolve) => {
          timer = setTimeout(() => {
            failures.push(`${what}: did not settle within ${settleMs} ms`);
            resolve(undefined);
          }, settleMs);
        }),
      ]);
      clearTimeout(timer);
      return answer;
    };
    const read = async (device: Replica, what: string): Promise<void> => {
      stage = what;
      const answer = await bounded(device.query(window, args), what);
      const rows = Array.isArray(answer) ? answer.length : -1;
      answers[what] = rows;
      if (rows !== 1) failures.push(`${what}: the query answered ${rows} rows of the 1 held`);
    };

    /** Where the write stands as the deployment answers: the open must read before it lands. */
    const order = { writing: false, settled: false, readBefore: false };
    const device = new Replica(path, url, {
      taps: {
        received: (text) => {
          if (!order.writing) return;
          if (text.includes('"type":"MutationResponse"') && text.includes('"inserts"'))
            order.settled = true;
          else if (!order.settled && text.includes('"groups"') && text.includes('"result":[]'))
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
    device.watch(window, args, () => {});
    await read(device, "pending");
    await bounded(device.idle(), "the write settled");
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

    stage = "released";
    const released = await this.released(join(stores, `reread-${run}-released`, "store.db"), {
      args,
      bounded,
    });
    if (released.calls !== 0)
      failures.push(
        `released: the device sent ${released.calls} embedded:page calls for the page its watch released`,
      );
    if (released.held !== 0)
      failures.push(`released: the store still held the page's row after the release's turn`);
    if (released.idles === 0)
      failures.push("released: replication did not read online and idle after the release");

    stage = "landed";
    const landed = await this.landed(join(stores, `reread-${run}-landed`, "store.db"), {
      run: `${run}-landed`,
      bounded,
    });
    failures.push(...landed.failures);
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
      released,
      landed,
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

  /**
   * {@link Watch}: an open's rows land when its read answers, and a store closed then holds the
   * page. The device replicates through a hop that delays what the deployment sends `LAG` ms; the
   * hop is cut as the read's answer arrives, the store closes, and reopens offline, where the query
   * answers the row its read landed. Online again it must read nothing again and receive no row
   * body, and answer the row. Counted: the reads and row bodies after the reopen.
   */
  private async landed(
    path: string,
    {
      run,
      bounded,
    }: {
      run: string;
      bounded: <T>(waited: Promise<T>, what: string) => Promise<T | undefined>;
    },
  ): Promise<{
    cut: boolean;
    offline: number;
    online: number;
    reads: number;
    bodies: number;
    failures: string[];
  }> {
    const { url } = this.setting;
    const failures: string[] = [];
    const args = { run, lo: 0, hi: 1 };
    await new ConvexHttpClient(url).mutation(seed, { run, count: 1, bytes: BODY });
    const hop = new Hop(new URL(url), LAG, 0);
    const via = await hop.open();
    const counts = { cut: false, reads: 0, bodies: 0 };
    const device = new Replica(path, via, {
      taps: {
        received: (text) => {
          if (counts.cut || !text.includes('"groups"')) return;
          counts.cut = true;
          hop.cut();
        },
      },
    });
    await device.open(true);
    const shown = await bounded(
      device.hold<unknown[]>(window, args, (answer) => answer.length === 1),
      "landed: the read's row",
    );
    await bounded(
      device.replication(({ status }) => status !== "online"),
      "landed: the network down",
    );
    await device.close();
    hop.close();

    const reopened = new Replica(path, url, {
      down: true,
      taps: {
        sent: (text) => {
          if (text.includes('"ModifyQuerySet"') && text.includes('"kind":"open"'))
            counts.reads += 1;
        },
        received: (text) => {
          const frame: unknown = JSON.parse(text);
          if (record(frame) && frame.type === "Transition")
            counts.bodies += RereadCheck.bodies(frame);
        },
      },
    });
    await reopened.open(true);
    // One watch held throughout, so the query's page is never released and opened again.
    let latest: unknown;
    const stop = reopened.watch<unknown[]>(window, args, (answer) => (latest = answer));
    const offline = await bounded(
      reopened.until<unknown[]>(window, args, () => true),
      "landed: the reopened store",
    );
    reopened.network.raise();
    await bounded(reopened.idle(), "landed: the reopened store idle");
    const online = latest;
    stop();
    await reopened.close();
    const rows = (answer: unknown): number => (Array.isArray(answer) ? answer.length : -1);
    if (shown === undefined) failures.push("landed: the read's row never showed");
    if (!counts.cut) failures.push("landed: no read answered");
    if (rows(offline) !== 1)
      failures.push(`landed: the reopened store answered ${rows(offline)} rows offline, not 1`);
    if (rows(online) !== 1)
      failures.push(`landed: the reopened store answered ${rows(online)} rows online, not 1`);
    if (counts.reads !== 0)
      failures.push(`landed: the reopened store read its page ${counts.reads} times again`);
    if (counts.bodies !== 0)
      failures.push(`landed: the reopened store received ${counts.bodies} row bodies again`);
    const report = { ...counts, offline: rows(offline), online: rows(online), failures };
    console.log(`reread landed: ${JSON.stringify(report)}`);
    return report;
  }

  /** The row bodies a transition carries: each `changes` entry of every page answer in it. */
  private static bodies(value: unknown): number {
    if (Array.isArray(value))
      return value.reduce<number>((sum, item) => sum + RereadCheck.bodies(item), 0);
    if (!record(value)) return 0;
    let sum = Array.isArray(value.changes) ? value.changes.length : 0;
    for (const [key, item] of Object.entries(value))
      if (key !== "changes") sum += RereadCheck.bodies(item);
    return sum;
  }

  /**
   * {@link Scope}, {@link Held}: a watch released lets its page go on the device alone, in the
   * release's own turn, sending no `embedded:page` call and queueing nothing, so replication reads
   * `online` and `idle` after it. A device-only call asked after the release answers once that
   * turn ran. Counted then: the calls sent, the page's row still held, and the idle states read.
   */
  private async released(
    path: string,
    {
      args,
      bounded,
    }: {
      args: { run: string; lo: number; hi: number };
      bounded: <T>(waited: Promise<T>, what: string) => Promise<T | undefined>;
    },
  ): Promise<{ calls: number; held: number; idles: number }> {
    const { url } = this.setting;
    const counts = { calls: 0, held: 0, idles: 0 };
    let released = false;
    const device = new Replica(path, url, {
      taps: {
        sent: (text) => {
          const frame = JSON.parse(text) as Record<string, unknown>;
          if (released && frame.type === "Mutation" && frame.udfPath === "embedded:page")
            counts.calls += 1;
        },
      },
    });
    await device.open(true);
    const stop = device.watch<unknown[]>(window, args, () => {});
    const shown = await bounded(
      device.until<{ _id: string }[]>(window, args, (answer) => answer.length === 1),
      "released: the held page",
    );
    await bounded(device.idle(), "released: the held page settled");
    released = true;
    stop();
    await bounded(device.query(late, { n: -1 }), "released: a call behind the release");
    for (const { _id } of shown ?? []) if (await device.holds("watch", _id)) counts.held += 1;
    const { replication } = await device.reach(() => true);
    if (replication.status === "online" && replication.sync === "idle") counts.idles += 1;
    await device.close();
    console.log(`reread released: ${JSON.stringify(counts)}`);
    return counts;
  }
}
