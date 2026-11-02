import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { Page } from "playwright";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { BrowserReplica } from "./tabs/replica";
import { Verdict } from "./verdict";
import type { Logs, Printed } from "../../../docs/spec/sync/hosted.yaml";

const watched = makeFunctionReference<"query">("logs:watched");
const write = makeFunctionReference<"mutation">("logs:write");
const seed = makeFunctionReference<"mutation">("watch:seed");

/** The deployment's changes of the Node device's page before its own write. */
const CHANGES = 4;
const WATCHED = /^\[CONVEX Q\(logs:watched\)\] \[LOG\] 'watched' (\d+)$/;
const RECORD = String.raw`^\[CONVEX M\(logs:write\)\] `;

/** What a record of `mark` prints, each once, as Convex's client prints a run of `logs:write`. */
function record(mark: string): RegExp[] {
  const m = mark.replace(/[.*+?^${}()|[\]\\]/g, String.raw`\$&`);
  return [
    String.raw`\[LOG\] 'wrote' '${m}'$`,
    String.raw`\[INFO\] 'info' '${m}'$`,
    String.raw`\[WARN\] 'warn' '${m}'$`,
    String.raw`\[ERROR\] 'error' '${m}'$`,
    String.raw`\[DEBUG\] 'debug' '${m}'$`,
    String.raw`\[LOG\] 'traced' '${m}' \n`,
    String.raw`\[INFO\] ${m}: \d+ms 'lap'$`,
    String.raw`\[INFO\] ${m}: \d+ms$`,
    String.raw`\[WARN\] Timer '${m}' does not exist$`,
    String.raw`\[WARN\] Timer '${m}-twice' already exists$`,
    String.raw`\[INFO\] ${m}-twice: \d+ms$`,
  ].map((line) => new RegExp(`${RECORD}${line}`, "s"));
}

/** The lines one client printed through Convex's logger, each `[CONVEX ...] [LEVEL] text`. */
class Lines {
  readonly lines: string[] = [];
  private readonly waiters = new Set<() => void>();

  take(args: readonly unknown[]): void {
    const [format, , text] = args;
    if (typeof format !== "string" || !format.startsWith("%c[CONVEX ")) return;
    this.lines.push(`${format.slice(2)} ${String(text)}`);
    for (const waiter of this.waiters) waiter();
  }

  holding(mark: string): Promise<void> {
    const lines = record(mark);
    return this.until(() => lines.every((line) => this.lines.some((held) => line.test(held))));
  }

  watched(n: number, count: number): Promise<void> {
    return this.until(() => this.ns.filter((held) => held === n).length >= count);
  }

  get ns(): number[] {
    return this.lines.flatMap((line) => {
      const n = WATCHED.exec(line)?.[1];
      return n === undefined ? [] : [Number(n)];
    });
  }

  judge(mark: string, owed: boolean, who: string): string[] {
    const failures: string[] = [];
    const mine = this.lines.filter((line) => line.includes(`'${mark}'`) || line.includes(mark));
    if (!owed) {
      if (mine.length > 0) failures.push(`${who} printed ${mine.length} lines of ${mark}`);
      return failures;
    }
    for (const line of record(mark)) {
      const count = this.lines.filter((held) => line.test(held)).length;
      if (count !== 1) failures.push(`${who} printed ${count} lines matching ${line.source}`);
    }
    const traced = mine.find((line) => line.includes("'traced'"));
    const first = traced?.split("\n").find((frame) => frame.trimStart().startsWith("at "));
    if (traced !== undefined && first?.includes("/convex/logs.ts") !== true)
      failures.push(`${who}'s trace of ${mark} names no frame of logs.ts first: ${traced}`);
    if (mine.length !== record(mark).length)
      failures.push(`${who} printed ${mine.length} lines of ${mark}, not ${record(mark).length}`);
    return failures;
  }

  private until(held: () => boolean): Promise<void> {
    return new Promise((resolve) => {
      const check = () => {
        if (!held()) return;
        this.waiters.delete(check);
        resolve();
      };
      this.waiters.add(check);
      check();
    });
  }
}

/** The `logs` product check (`bench/SPEC.md`, {@link Logs}, {@link Printed}): exits 1 when red. */
export class LogsCheck {
  constructor(
    private readonly setting: Setting,
    private readonly browser: { name: string; built: string } | undefined,
  ) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    const host = this.browser?.name ?? "node";
    const verdict = new Verdict(out, scale, "logs", this.browser?.name);
    verdict.watch();
    let stage = "open";
    const guard = setTimeout(
      () => verdict.fail(`the logs check stalled past its guard at ${stage}`),
      guardMs,
    );
    const settles = <T>(waited: Promise<T>, what: string): Promise<T> => {
      stage = what;
      return Promise.race([
        waited,
        new Promise<never>((_, reject) =>
          setTimeout(() => reject(new Error(`${what} did not settle`)), settleMs),
        ),
      ]);
    };
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const at = join(stores, `logs-${run}`);
    const mark = (name: string) => `${name}-${run}`;
    const failures: string[] = [];
    const printed: Record<string, string[]> = {};

    if (this.browser === undefined) {
      const heard = new Lines();
      const plain = console.log;
      console.log = (...args: unknown[]) => {
        heard.take(args);
        plain.apply(console, args);
      };
      const device = new Replica(join(at, "store.db"), url);
      await settles(device.open(true), "the open");
      const stop = device.watch(watched, { run, n: 0 }, () => undefined);
      await settles(heard.watched(0, 1), "the watch's first line");
      await settles(device.idle(), "idle after the open");
      for (let change = 1; change <= CHANGES; change += 1) {
        await hosted.mutation(seed, { run, count: 1, bytes: 8, from: 100 * change });
        await settles(
          heard.watched(0, 1 + change),
          `the line of the deployment's change ${change}`,
        );
        await settles(device.idle(), `idle after the deployment's change ${change}`);
      }
      await settles(device.mutation(write, { run, mark: mark("node") }), "the write");
      await settles(device.idle(), "idle after the write");
      await settles(heard.holding(mark("node")), "the record's lines");
      stop();
      await device.destroy();
      console.log = plain;
      failures.push(...heard.judge(mark("node"), true, "the device"));
      if (heard.ns.some((n) => n !== 0)) failures.push("the device printed another watch's lines");
      const runs = heard.ns.length;
      if (runs !== CHANGES + 2)
        failures.push(
          `the device printed its page ${runs} times for its open and ${CHANGES + 1} changes`,
        );
      printed.device = heard.lines;
    } else {
      const device = new BrowserReplica(this.browser.name, at, this.browser.built, url, 2);
      const heard = new Map<Page, Lines>();
      const listen = (page: Page): Lines => {
        const lines = new Lines();
        heard.set(page, lines);
        page.on("console", (message) => {
          void Promise.all(message.args().map((arg) => arg.jsonValue())).then(
            (args) => lines.take(args),
            () => undefined,
          );
        });
        return lines;
      };
      const call = (page: Page, name: string) =>
        settles(
          page.evaluate(([path, args]) => tab.mutation(path, args), [
            "logs:write",
            JSON.stringify({ run, mark: mark(name) }),
          ] as const),
          `${name}'s write`,
        );
      await settles(device.open(true), "the open");
      await settles(device.idle(), "the first idle");
      const [leading, following] = device.pages;
      if (leading === undefined || following === undefined)
        throw new Error("the browser device opened fewer than two tabs");
      const leader = listen(leading);
      const follower = listen(following);
      for (const [page, n] of [
        [leading, 0],
        [following, 1],
      ] as const)
        await page.evaluate(([id, args]) => tab.watch(id, "logs:watched", args), [
          1_000 + n,
          JSON.stringify({ run, n }),
        ] as const);
      await settles(
        Promise.all([leader.watched(0, 1), follower.watched(1, 1)]),
        "each page's first lines",
      );
      await hosted.mutation(seed, { run, count: 1, bytes: 8, from: 100 });
      await settles(
        Promise.all([leader.watched(0, 2), follower.watched(1, 2)]),
        "each page's lines after the deployment's change",
      );
      await call(following, "f1");
      await call(leading, "l1");
      await settles(device.idle(), "idle after the online writes");
      await settles(
        Promise.all([follower.holding(mark("f1")), leader.holding(mark("l1"))]),
        "the online records' lines",
      );

      await device.link(false);
      await call(following, "f2");
      await call(leading, "l2");
      const promotion = await settles(
        device.failover("close", async () => {
          await device.link(true);
          return await device.query(watched, { run, n: 1 });
        }),
        "the failover",
      );
      if (!promotion.promoted)
        failures.push(`the follower did not take the store: ${promotion.error ?? "unknown"}`);
      const joined = device.pages.at(-1);
      if (joined === undefined || joined === following)
        throw new Error("the failover opened no tab to follow the new leader");
      const third = listen(joined);
      await settles(device.idle(), "idle after the handoff");
      await settles(follower.holding(mark("f2")), "the follower's offline record's lines");
      await call(joined, "t1");
      await settles(device.idle(), "idle after the third tab's write");
      await settles(third.holding(mark("t1")), "the third tab's record's lines");
      await device.destroy();

      if (leader.ns.some((n) => n !== 0))
        failures.push("the leader printed the follower's page's lines");
      if (follower.ns.some((n) => n !== 1))
        failures.push("the follower printed the leader's page's lines");
      failures.push(
        ...follower.judge(mark("f1"), true, "the follower"),
        ...leader.judge(mark("f1"), false, "the leader"),
        ...leader.judge(mark("l1"), true, "the leader"),
        ...follower.judge(mark("l1"), false, "the follower"),
        ...follower.judge(mark("f2"), true, "the follower"),
        ...third.judge(mark("f2"), false, "the third tab"),
        ...follower.judge(mark("l2"), false, "the follower"),
        ...third.judge(mark("l2"), false, "the third tab"),
        ...third.judge(mark("t1"), true, "the third tab"),
        ...follower.judge(mark("t1"), false, "the follower"),
      );
      printed.leader = leader.lines;
      printed.follower = follower.lines;
      printed.third = third.lines;
    }
    clearTimeout(guard);
    for (const [who, lines] of Object.entries(printed))
      if (lines.some((line) => line.includes("embedded-record")))
        failures.push(`${who} printed a record's tag`);
    for (const [who, lines] of Object.entries(printed))
      console.error(`logs: ${host} ${who} printed ${lines.length} lines`);
    for (const failure of failures) console.error(`logs: ${failure}`);
    const measured: Row = {
      browser: host,
      scale,
      subject: "embedded",
      workload: "logs",
      phase: "once",
      ops: Object.values(printed).reduce((total, lines) => total + lines.length, 0),
      ms: performance.now() - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: host,
      rows: [measured],
      scale,
      printed,
      check: { pass: failures.length === 0, failures },
    };
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.logs.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
