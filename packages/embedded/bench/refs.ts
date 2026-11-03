import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Bound, Held } from "../../../docs/spec/storage/ids.md";
import type { Inflight } from "../../../docs/spec/sync/status.yaml";

const insert = makeFunctionReference<"mutation">("refs:insert");
const keep = makeFunctionReference<"mutation">("refs:keep");
const list = makeFunctionReference<"query">("refs:list");

type Ref = { _id: string; n: number; ref?: string };

/**
 * The `refs` product check: {@link Bound} for an id a device minted offline
 * held in a plain string position, an argument validated `v.string()` and a field that stores it.
 * One device on the addon, its network cut and raised, against the private backend `run.ts
 * --venue backend` deployed the bench's application to (`linear/convex/refs.ts`), holding a watch of
 * the run's rows throughout, as an app naming a row holds it ({@link Held}).
 *
 * 1. `settled`: offline the device inserts row 0; online it settles; offline again `refs:keep`
 *    writes row 1 naming row 0 by the minted id the insert answered, then the network comes back.
 * 2. `batched`: offline the device inserts row 2 and writes row 3 naming it, both queued together,
 *    then the network comes back.
 *
 * `refs:keep` refuses an id its lookup cannot find, so a minted id reaching the deployment rejects
 * the write. The deployment must hold all four rows, each named row by its hosted id, and the
 * device the same rows under the same ids. {@link Inflight}: offline, the device counts the unsent
 * insert in flight (`inflightMutations` above zero) and, settled, none. Waits are bounded by `EMBEDDED_CHECKS_SETTLE_MS` as a
 * hang guard; it writes `PREFIX.backend.SCALE.refs.json` and exits 1 when red.
 */
export class RefsCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "refs");
    let stage = "open";
    const guard = setTimeout(
      () => verdict.fail(`the refs check stalled past its guard at ${stage}`),
      guardMs,
    );
    const failures: string[] = [];
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const device = new Replica(join(stores, `refs-${run}`, "store.db"), url);
    await device.open(true);

    const bounded = async (what: string, waited: Promise<void>) => {
      let timer: ReturnType<typeof setTimeout> | undefined;
      const late = new Promise<false>((resolve) => {
        timer = setTimeout(() => resolve(false), settleMs);
      });
      const landed = await Promise.race([waited.then(() => true as const), late]);
      clearTimeout(timer);
      if (!landed) failures.push(`${stage}: ${what} within ${settleMs} ms (${device.fault ?? ""})`);
    };
    const minted = (id: unknown): string => {
      const text = String(id);
      if (!text.startsWith("refs|"))
        failures.push(`${stage}: the offline insert answered ${text}, not a minted id`);
      return text;
    };
    await bounded("the device to come online", device.idle());
    const stop = device.watch<Ref[]>(list, { run }, () => undefined);

    stage = "settled";
    device.network.cut();
    const first = minted(await device.mutation(insert, { run, n: 0 }));
    let unsent = 0;
    await bounded(
      "the unsent insert to count in flight",
      device
        .reach(({ session }) => session.inflightMutations > 0)
        .then(({ session }) => {
          unsent = session.inflightMutations;
        }),
    );
    device.network.raise();
    await bounded("row 0 to settle", device.idle());
    const settled = (await device.reach(() => true)).session.inflightMutations;
    if (settled !== 0) failures.push(`${stage}: settled, the device counts ${settled} in flight`);
    device.network.cut();
    await device.mutation(keep, { run, n: 1, ref: first });
    device.network.raise();
    await bounded("row 1 to settle", device.idle());

    stage = "batched";
    device.network.cut();
    const second = minted(await device.mutation(insert, { run, n: 2 }));
    await device.mutation(keep, { run, n: 3, ref: second });
    device.network.raise();
    await bounded("rows 2 and 3 to settle", device.idle());

    stage = "landed";
    const there = (await hosted.query(list, { run })) as Ref[];
    const here = (await device.query(list, { run })) as Ref[];
    stop();
    const named = (rows: readonly Ref[], n: number) =>
      rows.find((row) => row.n === n + 1)?.ref === rows.find((row) => row.n === n)?._id;
    const hostedNamed = [0, 2].filter((n) => named(there, n)).length;
    const deviceNamed = [0, 2].filter((n) => named(here, n)).length;
    if (there.length !== 4 || hostedNamed !== 2)
      failures.push(`landed: the deployment holds ${JSON.stringify(there)}`);
    if (JSON.stringify(here) !== JSON.stringify(there))
      failures.push(`landed: the device holds ${JSON.stringify(here)}`);
    await device.destroy();
    clearTimeout(guard);

    for (const failure of failures) console.error(`refs: ${failure}`);
    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "refs",
      phase: "once",
      ops: 4,
      ms: performance.now() - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: "node",
      rows: [row],
      scale,
      minted: [first, second],
      inflight: { unsent, settled },
      hostedRows: there.length,
      hostedNamed,
      deviceNamed,
      check: { pass: failures.length === 0, failures },
    };
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.refs.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
