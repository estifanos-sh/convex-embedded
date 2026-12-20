import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Replica } from "./linear/replica";
import type { Venue } from "./search";
import type { Row } from "./verdict";
import type { Complete, Seeked } from "../../../docs/spec/queries/pagination.yaml";

const pad = makeFunctionReference<"mutation">("notes:pad");
const unpad = makeFunctionReference<"mutation">("watch:unpad");
const padded = makeFunctionReference<"query">("watch:padded");

/** The rows seeded, the first page the device holds, and the page it then runs itself offline. */
const ROWS = 30;
const HELD = 10;
const OWN = 5;

type Page = { page: { n: number }[]; isDone: boolean; continueCursor: string };

/**
 * The `seeked` product check: {@link Seeked}. Every row of `watch:padded` shares its index's one
 * value, so a page's place is its rows' creation time and id alone. One Node device holds the
 * list's first `HELD` rows and, offline, runs another view's first `OWN` over them, a page no
 * copy answers ({@link Complete}), which hands it a cursor of its own, and
 * the deployment deletes the last row that page listed. Online again, the next page from that
 * cursor reads rows the device does not hold, so the deployment runs it past the device's
 * boundary: it must list the `HELD` rows after the device's page, as Convex's pages tile a list,
 * repeating none of that page and skipping none after it.
 */
export class SeekedCheck {
  constructor(private readonly setting: Venue) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    let stage = "seed";
    const guard = setTimeout(() => {
      console.error(`seeked: stalled past its guard at ${stage}`);
      process.exit(1);
    }, guardMs);
    const failures: string[] = [];
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    await hosted.mutation(pad, { run, from: 0, count: ROWS });
    const device = new Replica(join(stores, `seeked-${run}`, "store.db"), url);
    await device.open(true);

    stage = "held";
    let held!: () => void;
    const holding = new Promise<void>((resolve) => (held = resolve));
    const stop = device.watch(
      padded,
      { run, view: "held", paginationOpts: { numItems: HELD, cursor: null } },
      (answer) => {
        if ((answer as Page).page.length === HELD) held();
      },
    );
    await holding;

    stage = "own";
    await device.online(false);
    const own = (await device.query(padded, {
      run,
      view: "own",
      paginationOpts: { numItems: OWN, cursor: null },
    })) as Page;
    const boundary = own.page.at(-1)?.n;
    if (boundary === undefined) failures.push("own: the device's page listed no row");
    else await hosted.mutation(unpad, { run, n: boundary });

    stage = "next";
    await device.online(true);
    await device.reach(({ session }) => session.isWebSocketConnected);
    const next = (await device.query(padded, {
      run,
      view: "own",
      paginationOpts: { numItems: HELD, cursor: own.continueCursor },
    })) as Page;
    const listed = own.page.map(({ n }) => n);
    const answered = next.page.map(({ n }) => n);
    const want = Array.from({ length: HELD }, (_, k) => OWN + k);
    const repeated = answered.filter((n) => listed.includes(n));
    if (repeated.length > 0)
      failures.push(`next: repeats ${JSON.stringify(repeated)} of the page before it`);
    if (JSON.stringify(answered) !== JSON.stringify(want))
      failures.push(`next: listed ${JSON.stringify(answered)} in place of ${JSON.stringify(want)}`);
    stop();

    stage = "close";
    await device.close();
    clearTimeout(guard);

    for (const failure of failures) console.error(`seeked: ${failure}`);
    const row: Row = { browser: "node", scale, workload: "seeked", ops: 1 };
    const report = {
      browser: "node",
      rows: [row],
      scale,
      settleMs,
      own: listed,
      next: answered,
      check: { pass: failures.length === 0, failures },
    };
    console.log(`seeked: own ${JSON.stringify(listed)} next ${JSON.stringify(answered)}`);
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.seeked.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
