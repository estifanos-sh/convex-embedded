import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { makeFunctionReference } from "convex/server";

import { Replica, type ReplicaPort } from "./linear/replica";
import { Hop } from "./reload";
import type { Setting } from "./search";
import { BrowserReplica } from "./tabs/replica";
import { Verdict, type Row } from "./verdict";
import type { Unlanded } from "../../../docs/spec/storage/ids.md";

const seed = makeFunctionReference<"mutation">("watch:seed");
const refuse = makeFunctionReference<"mutation">("unlanded:refuse");

/** What the deployment's frames are delayed by on their way to the device, as over a real network. */
const LAG = 150;
/** How many inserts each leg times: alone, right after an online throw, and offline after one. */
const INSERTS = 8;

/** The middle of `values`, in milliseconds to a tenth. */
function median(values: readonly number[]): number {
  const sorted = values.toSorted((a, b) => a - b);
  return Math.round((sorted[Math.floor(sorted.length / 2)] ?? 0) * 10) / 10;
}

/** One insert behind a throw: how long it took, and whether the throw was still unanswered then. */
interface Behind {
  readonly ms: number;
  readonly ahead: boolean;
}

/**
 * The `unlanded` product check: what an insert costs a device ({@link Unlanded}) alone, right
 * after a call whose device run throws and offline once that call was sent. One device, on the
 * addon in this process or a browser (`--host browser`), replicating with the private backend
 * `run.ts --race product` deployed the bench's application to through a `Hop` that delays the
 * deployment's frames by `LAG`. It reports each leg's median latency and how many inserts
 * returned while the throw ahead of them was still unanswered, and asserts nothing of what the
 * rows became.
 *
 * Waits are bounded by `EMBEDDED_CHECKS_SETTLE_MS` as a hang guard; it writes
 * `PREFIX.backend.SCALE.unlanded.json` and exits 1 when a wait is exceeded.
 */
export class UnlandedCheck {
  constructor(
    private readonly setting: Setting,
    private readonly browser: { name: string; built: string } | undefined,
  ) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    const host = this.browser?.name ?? "node";
    const verdict = new Verdict(out, scale, "unlanded", this.browser?.name);
    let stage = "open";
    const guard = setTimeout(
      () => verdict.fail(`the unlanded check stalled past its guard at ${stage}`),
      guardMs,
    );
    const settles = <T>(waited: Promise<T>, what: string): Promise<T> =>
      Promise.race([
        waited,
        new Promise<never>((_, reject) =>
          setTimeout(() => reject(new Error(`${what} did not settle`)), settleMs),
        ),
      ]);
    const run = crypto.randomUUID().slice(0, 8);
    const at = join(stores, `unlanded-${run}`);
    const hop = new Hop(new URL(url), LAG);
    const via = await hop.open();
    const browsing =
      this.browser === undefined
        ? undefined
        : new BrowserReplica(this.browser.name, at, this.browser.built, via, 1);
    const device: ReplicaPort = browsing ?? new Replica(join(at, "store.db"), via);
    await device.open(true);
    await settles(device.idle(), "the first idle");

    const extra = `${run}+`;
    const insert = async (n: number): Promise<number> => {
      const begun = performance.now();
      await settles(device.mutation(seed, { run: extra, count: 1, bytes: 16, from: n }), "insert");
      return performance.now() - begun;
    };
    const alone: number[] = [];
    stage = "inserts alone";
    for (let k = 0; k < INSERTS; k += 1) alone.push(await insert(k));
    const throwing = (n: number) => {
      let answered = false;
      const refusal = device.mutation(refuse, { run, n }).then(
        () => undefined,
        () => undefined,
      );
      void refusal.finally(() => (answered = true));
      return { refusal, answered: () => answered };
    };
    stage = "inserts behind a throw";
    const online: Behind[] = [];
    for (let k = 0; k < INSERTS; k += 1) {
      const thrown = throwing(k);
      const ms = await insert(INSERTS + k);
      const ahead = !thrown.answered();
      await settles(thrown.refusal, "the throw");
      online.push({ ms, ahead });
    }
    stage = "inserts offline behind a sent throw";
    const offline: Behind[] = [];
    for (let k = 0; k < INSERTS; k += 1) {
      await settles(device.idle(), "idle before the throw");
      const sent = hop.sends();
      const thrown = throwing(INSERTS + k);
      await settles(sent, "the throw's send");
      hop.cut();
      if (browsing !== undefined) await settles(browsing.network(false), "going offline");
      else if (device instanceof Replica) {
        await device.online(false);
        await settles(
          device.replication((state) => state.status !== "online"),
          "leaving online",
        );
      }
      const ms = await insert(2 * INSERTS + k);
      const ahead = !thrown.answered();
      hop.raise();
      if (browsing !== undefined) await settles(browsing.network(true), "going online");
      else if (device instanceof Replica) await device.online(true);
      await settles(thrown.refusal, "the sent throw");
      offline.push({ ms, ahead });
    }
    stage = "idle";
    await settles(device.idle(), "the last idle");
    await device.destroy();
    hop.close();
    clearTimeout(guard);

    const latency = {
      alone: median(alone),
      online: median(online.map((each) => each.ms)),
      offline: median(offline.map((each) => each.ms)),
    };
    const legs = { online, offline };
    const ahead = {
      online: online.filter((each) => each.ahead).length,
      offline: offline.filter((each) => each.ahead).length,
    };
    console.error(
      `unlanded: ${host} insert p50 ${latency.alone} ms alone, ${latency.online} ms behind an online throw (${ahead.online} of ${INSERTS} ahead of its answer), ${latency.offline} ms offline behind a sent throw (${ahead.offline} of ${INSERTS})`,
    );
    const measured: Row = {
      browser: host,
      scale,
      workload: "unlanded",
      ops: 3 * INSERTS,
    };
    const report = {
      browser: host,
      rows: [measured],
      scale,
      latency,
      ahead,
      legs,
      check: { pass: true, failures: [] },
    };
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.unlanded.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, JSON.stringify(report, null, 2));
    }
    process.exit(0);
  }
}
