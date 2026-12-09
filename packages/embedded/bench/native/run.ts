import { Platform } from "react-native";

import { Linear } from "../linear/data";
import { Race } from "../linear/measure";
import { linearSizes } from "../linear/sizes";
import { DeviceAb } from "./ab";
import { HostsRun } from "./hosts";
import { Reconnect } from "./reconnect";
import { DeviceSubject } from "./subject";

/** The prefix of every line the run logs, which `diagnose.ts` reads off the device's log. */
export const MARK = "convex-embedded-diagnostics";

const SEED = 20260924;
/** The workloads the device runs: the bench's field and file workloads. */
const WORKLOADS = ["text", "items", "page", "files"] as const;

/**
 * The bench's field and file workloads on this device, each row logged as one JSON line under
 * `MARK` as it lands, an `error` line for a workload that failed, then a `done` line. A build given
 * a deployment (`EXPO_PUBLIC_EMBEDDED_BENCH_URL`) runs the reconnect check against it instead, and
 * one built with `EXPO_PUBLIC_EMBEDDED_AB` the A/B harness (`../ab`), and one built with
 * `EXPO_PUBLIC_EMBEDDED_HOSTS` the host comparison's React Native side (`./hosts`).
 */
export async function run(): Promise<void> {
  const url = process.env.EXPO_PUBLIC_EMBEDDED_BENCH_URL;
  if (url !== undefined && url !== "") {
    try {
      await new Reconnect(url, MARK).check(`reconnect-${Date.now()}.store`);
    } catch (error) {
      const detail =
        error instanceof Error ? `${error.message}\n${error.stack ?? ""}` : String(error);
      console.log(`${MARK} error ${JSON.stringify({ workload: "reconnect", detail })}`);
    }
    console.log(`${MARK} done`);
    return;
  }
  if (process.env.EXPO_PUBLIC_EMBEDDED_HOSTS === "1") {
    try {
      await new HostsRun(`rn-${Platform.OS}`, MARK).run(`hosts-${Date.now()}.store`);
    } catch (error) {
      const detail =
        error instanceof Error ? `${error.message}\n${error.stack ?? ""}` : String(error);
      console.log(`${MARK} error ${JSON.stringify({ workload: "hosts", detail })}`);
    }
    console.log(`${MARK} done`);
    return;
  }
  if (process.env.EXPO_PUBLIC_EMBEDDED_AB === "1") {
    try {
      await new DeviceAb(
        Platform.OS,
        MARK,
        Number(process.env.EXPO_PUBLIC_EMBEDDED_LINEAR_ITEMS ?? 4096),
        Number(process.env.EXPO_PUBLIC_EMBEDDED_AB_ROUNDS ?? 300),
      ).run(`ab-${Date.now()}.store`);
    } catch (error) {
      const detail =
        error instanceof Error ? `${error.message}\n${error.stack ?? ""}` : String(error);
      console.log(`${MARK} error ${JSON.stringify({ workload: "ab", detail })}`);
    }
    console.log(`${MARK} done`);
    return;
  }
  const race = new Race(
    {
      name: Platform.OS,
      trace: null,
      workloads: null,
      traceStart: () => Promise.resolve(false),
      traceStop: () => Promise.resolve(),
      memory: (subject) => subject.memory(),
      usage: () => Promise.resolve(0),
    },
    500,
    // The build inlines these from the `EMBEDDED_LINEAR_*` sizes `diagnose.ts` was given.
    linearSizes({
      EMBEDDED_LINEAR_KEYSTROKES: process.env.EXPO_PUBLIC_EMBEDDED_LINEAR_KEYSTROKES,
      EMBEDDED_LINEAR_ITEMS: process.env.EXPO_PUBLIC_EMBEDDED_LINEAR_ITEMS,
      EMBEDDED_LINEAR_FILE_BYTES: process.env.EXPO_PUBLIC_EMBEDDED_LINEAR_FILE_BYTES,
      EMBEDDED_LINEAR_FILE_READS: process.env.EXPO_PUBLIC_EMBEDDED_LINEAR_FILE_READS,
      EMBEDDED_LINEAR_PAGES: process.env.EXPO_PUBLIC_EMBEDDED_LINEAR_PAGES,
    }),
  );
  // The field and file workloads read nothing of the Linear data but the plan's first list.
  const dataset = Linear.dataset(100, SEED);
  const plan = Linear.plan(dataset, 1);
  const subject = new DeviceSubject(`diagnostics-${Date.now()}.store`);
  try {
    for (const workload of WORKLOADS) {
      const before = race.rows.length;
      const checked = race.checks.length;
      try {
        await race.run(subject, dataset, plan, 0, workload);
      } catch (error) {
        const detail =
          error instanceof Error ? `${error.message}\n${error.stack ?? ""}` : String(error);
        console.log(`${MARK} error ${JSON.stringify({ workload, detail })}`);
        await subject.close();
      }
      for (const row of race.rows.slice(before)) console.log(`${MARK} ${JSON.stringify(row)}`);
      for (const check of race.checks.slice(checked))
        if (!check.pass)
          console.log(`${MARK} error ${JSON.stringify({ workload, detail: check.detail })}`);
    }
    console.log(`${MARK} done`);
  } finally {
    await subject.destroy();
  }
}
