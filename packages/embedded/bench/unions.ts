import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { GenericId } from "convex/values";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Deployment } from "../../../docs/spec/mutations/online.yaml";

const seed = makeFunctionReference<"mutation">("notes:seed");
const notes = makeFunctionReference<"query">("notes:list");
const post = makeFunctionReference<"mutation">("entries:post");
const voided = makeFunctionReference<"mutation">("entries:voided");
const forge = makeFunctionReference<"mutation">("entries:forge");
const list = makeFunctionReference<"query">("entries:list");
const named = makeFunctionReference<"query">("entries:named");
const amounted = makeFunctionReference<"query">("entries:amounted");

type Entry =
  | { _id: string; kind: "posted"; amount: number; note?: string }
  | { _id: string; kind: "voided"; reason: string };

/** An entry as both sides hold it, its ids aside: the device names rows by its own. */
const shown = (entries: readonly Entry[]): string[] =>
  entries
    .map((entry) =>
      entry.kind === "posted"
        ? `posted ${entry.amount}${entry.note === undefined ? "" : " noted"}`
        : `voided ${entry.reason}`,
    )
    .sort();

/**
 * The `unions` product check: a table declared by a union of objects (`linear/convex/entries.ts`),
 * end to end, with one device on the addon in this process against the private backend `run.ts
 * --venue backend` deployed the bench's application to.
 *
 * 1. `online`: the device posts an entry naming a note and one naming none, and voids one; the
 *    deployment replays each, and both hold the same three.
 * 2. `refused`: an entry no member of the union holds, written online, is answered by the
 *    deployment with Convex's own schema error, as a Convex client's call of it is: the device run
 *    threw, so the call goes there ({@link Deployment}), and nothing is written.
 * 3. `hosted`: the deployment posts one, and the device holds it.
 * 4. `offline`: the device, reopened with no deployment, refuses the same entry itself with
 *    `EMBEDDED_INVALID_ARGUMENT`, and voids one; reopened online, it replays the void alone.
 * 5. `indexes`: the index on an id and the one on a field only posted entries declare answer the
 *    same rows on the device and on the deployment.
 *
 * Every wait is bounded by `EMBEDDED_CHECKS_SETTLE_MS` and the run by `EMBEDDED_BENCH_GUARD_MS`.
 * It writes `PREFIX.backend.SCALE.unions.json` and exits 1 when red.
 */
export class UnionsCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    let stage = "start";
    const verdict = new Verdict(out, scale, "unions");
    const guard = setTimeout(
      () => verdict.fail(`the check stalled past its guard at ${stage}`),
      guardMs,
    );
    const hosted = new ConvexHttpClient(url);
    const failures: string[] = [];
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    const amount = Number.parseInt(run, 16);
    const path = join(stores, `unions-${run}`, "store.db");
    stage = "seed";
    await hosted.mutation(seed, { run, count: 1 });
    let device = new Replica(path, url);
    await device.open(true);
    const held = await device.until<{ page: { _id: GenericId<"notes"> }[] }>(
      notes,
      { run, paginationOpts: { numItems: 1, cursor: null } },
      (answer) => answer.page.length === 1,
    );
    const note = held.page[0]?._id;
    if (note === undefined) throw new Error("unions: the seed made no note");
    const deployed = (await hosted.query(notes, {
      run,
      paginationOpts: { numItems: 1, cursor: null },
    })) as { page: { _id: GenericId<"notes"> }[] };
    const hostedNote = deployed.page[0]?._id ?? note;

    /** Waits until the deployment and the device both hold `expected`, entry for entry. */
    const lands = async (expected: readonly string[]) => {
      const want = JSON.stringify([...expected].sort());
      const deadline = performance.now() + settleMs;
      let last = "";
      while (performance.now() < deadline) {
        const there = shown((await hosted.query(list, { run })) as Entry[]);
        const here = shown((await device.query(list, { run })) as Entry[]);
        last = `deployment ${JSON.stringify(there)}, device ${JSON.stringify(here)}`;
        if (JSON.stringify(there) === want && JSON.stringify(here) === want) return;
        await new Promise((resolve) => setTimeout(resolve, 250));
      }
      failures.push(`${stage}: ${want} to land within ${settleMs} ms: ${last}`);
    };
    const write = async (reference: typeof post, args: Record<string, string | number>) => {
      try {
        await device.mutation(reference, args);
      } catch (error) {
        failures.push(`${stage}: the device's write failed: ${String(error).slice(0, 300)}`);
      }
    };
    device.watch(list, { run }, () => {});

    stage = "online";
    await write(post, { run, amount, note });
    await write(post, { run, amount: amount + 1 });
    await write(voided, { run, reason: "online" });
    const online = [`posted ${amount} noted`, `posted ${amount + 1}`, "voided online"];
    await lands(online);

    stage = "refused";
    try {
      await device.mutation(forge, { entry: { run, kind: "voided", amount } });
      failures.push("refused: the device took an entry no member of the union holds");
    } catch (error) {
      if (!String(error).includes("does not match the schema"))
        failures.push(
          `refused: the deployment refused it otherwise: ${String(error).slice(0, 300)}`,
        );
    }
    await lands(online);

    stage = "hosted";
    await hosted.mutation(post, { run, amount: amount + 2 });
    const both = [...online, `posted ${amount + 2}`];
    await lands(both);

    stage = "offline";
    await device.close();
    device = new Replica(path, url);
    await device.open(false);
    try {
      await device.mutation(forge, { entry: { run, kind: "voided", amount } });
      failures.push("offline: the device took an entry no member of the union holds");
    } catch (error) {
      if (
        Reflect.get(Object(error), "code") !== "EMBEDDED_INVALID_ARGUMENT" ||
        !String(error).includes("does not match any union member")
      )
        failures.push(`offline: the device refused it otherwise: ${String(error).slice(0, 300)}`);
    }
    await write(voided, { run, reason: "offline" });
    await device.close();
    device = new Replica(path, url);
    await device.open(true);
    device.watch(list, { run }, () => {});
    await lands([...both, "voided offline"]);

    stage = "indexes";
    const pairs: Array<[string, unknown, unknown]> = [
      [
        "by_note",
        shown((await device.query(named, { note })) as Entry[]),
        shown((await hosted.query(named, { note: hostedNote })) as Entry[]),
      ],
      [
        "by_amount",
        shown((await device.query(amounted, { amount })) as Entry[]),
        shown((await hosted.query(amounted, { amount })) as Entry[]),
      ],
    ];
    const indexed = JSON.stringify([`posted ${amount} noted`]);
    for (const [index, here, there] of pairs)
      if (JSON.stringify(here) !== indexed || JSON.stringify(there) !== indexed)
        failures.push(
          `indexes: ${index} answered ${JSON.stringify(here)} on the device and ${JSON.stringify(there)} on the deployment`,
        );
    await device.destroy();
    const ended = performance.now();
    clearTimeout(guard);

    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "unions",
      phase: "once",
      ops: 6,
      ms: ended - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: "node",
      rows: [row],
      timed: [(performance.timeOrigin + started) / 1000, (performance.timeOrigin + ended) / 1000],
      check: {
        pass: failures.length === 0,
        failures,
        root: "not exposed by the product",
        lost: 0,
        intended: { heads: 0, rejected: 0 },
        happened: { heads: 0, rejected: 0 },
        cascade: { count: 0, records: 0, fraction: 0 },
        devices: [{ device: 0, idle: true, valuesMatch: failures.length === 0 }],
      },
    };
    for (const failure of failures) console.error(`unions: ${failure}`);
    if (out !== undefined) {
      const reportPath = `${out}.backend.${scale}.unions.json`;
      await mkdir(dirname(reportPath), { recursive: true });
      await writeFile(reportPath, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
