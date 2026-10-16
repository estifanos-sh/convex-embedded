import { Platform } from "react-native";

import { Linear } from "../../../packages/embedded/bench/linear/data";
import { Race } from "../../../packages/embedded/bench/linear/measure";
import { linearSizes } from "../../../packages/embedded/bench/linear/sizes";
import { Reconnect } from "./reconnect";
import { DeviceSubject } from "./subject";

/** The prefix of every line the run logs, which `tool demo diagnose` reads off the device's log. */
export const MARK = "convex-embedded-diagnostics";

const SEED = 20260924;
/** The workloads the device runs: the bench's field and file workloads. */
const WORKLOADS = ["text", "items", "page", "files"] as const;

/**
 * The bench's field and file workloads on this device, each row logged as one JSON line under
 * `MARK` as it lands, an `error` line for a workload that failed, then a `done` line. A build given
 * a deployment (`EXPO_PUBLIC_EMBEDDED_BENCH_URL`) runs the reconnect check against it instead.
 */
export async function run(): Promise<void> {
  const url = process.env.EXPO_PUBLIC_EMBEDDED_BENCH_URL;
  if (url !== undefined && url !== "") {
    try {
      await new Reconnect(url, MARK).check(`reconnect-${Date.now()}.sqlite3`);
    } catch (error) {
      const detail =
        error instanceof Error ? `${error.message}\n${error.stack ?? ""}` : String(error);
      console.log(`${MARK} error ${JSON.stringify({ workload: "reconnect", detail })}`);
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
    // The build inlines these from the `EMBEDDED_LINEAR_*` sizes `tool demo diagnose` was given.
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
  const subject = new DeviceSubject(`diagnostics-${Date.now()}.sqlite3`);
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
