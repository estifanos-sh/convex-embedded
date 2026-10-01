import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test, vi } from "vitest";

import { Host, type Address, type Cost } from "../testkit/hosted";
import { KINDS, Workload, drop, flat } from "../testkit/fold";
import { settings } from "../testkit/merge/history";

vi.setConfig({ testTimeout: 3_600_000 });

const sum = (steps: readonly Cost[], key: keyof Cost) =>
  steps.reduce((total, step) => total + step[key], 0);
const most = (steps: readonly Cost[], key: keyof Cost) =>
  steps.reduce((widest, step) => Math.max(widest, step[key]), 0);

/** Every step of a drawn field's arena rebuild at `entries` entries of `kind`. */
async function rebuilt(kind: (typeof KINDS)[number], entries: number): Promise<Cost[]> {
  const at: Address = { table: "projects", rowId: `projects:${kind}`, field: "board" };
  const host = new Host();
  const workload = new Workload(at, kind);
  await workload.seed(host, entries);
  await host.fold(at);
  await drop(host, at);
  return await host.rebuild(at);
}

test("an arena rebuild spends at most a fold's execution bound a step, and steps linear in its entries, at 1x and 10x", async () => {
  vi.useFakeTimers();
  await hegel.testAsync(async (tc) => {
    const kind = tc.draw(gs.sampledFrom(KINDS));
    const small = await rebuilt(kind, 512);
    const large = await rebuilt(kind, 5_120);
    const shape = (steps: readonly Cost[]) => ({
      steps: steps.length,
      documentsRead: sum(steps, "documentsRead"),
      bytesRead: sum(steps, "bytesRead"),
      documentsWritten: sum(steps, "documentsWritten"),
      bytesWritten: sum(steps, "bytesWritten"),
      step: {
        queries: most(steps, "queries"),
        documentsRead: most(steps, "documentsRead"),
        bytesRead: most(steps, "bytesRead"),
        documentsWritten: most(steps, "documentsWritten"),
        bytesWritten: most(steps, "bytesWritten"),
      },
    });
    const [one, ten] = [shape(small), shape(large)];
    console.log(JSON.stringify({ kind, one, ten }));
    // Each step spends at most the execution bound a fold does, whatever the field holds, and the
    // steps grow with the entries: the rebuild's whole work is linear in them. A small arena's
    // step touches fewer leaves than its budget allows, so step against step is no measure.
    flat(small);
    flat(large);
    expect(ten.steps).toBeLessThanOrEqual(12 * one.steps + 2);
  }, settings(3));
  vi.useRealTimers();
});
