import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test, vi } from "vitest";

import { FOLD_OPERATIONS } from "../../src/component/merge/field";
import { BUCKETS, encoder, equivalent, unfolded, Workload } from "../testkit/fold";
import { Host, type Address } from "../testkit/hosted";
import { settings } from "../testkit/merge/history";

vi.setConfig({ testTimeout: 1_800_000 });

test("a push schedules a fold before one writer's tail reaches the fold budget", async () => {
  await hegel.testAsync(async (tc) => {
    const at: Address = { table: "projects", rowId: "projects:trigger", field: "board" };
    const host = new Host();
    const board = new Workload(at, "map");
    await board.open(host);
    const groups = tc.draw(gs.integers({ minValue: 1, maxValue: 96 }));
    for (let group = 0; group < groups; group += 1) {
      const size = tc.draw(gs.integers({ minValue: 1, maxValue: 160 }));
      const offset = tc.draw(gs.integers({ minValue: 0, maxValue: 4_000 }));
      await board.writer.push(host, () =>
        Array.from({ length: size }, (_, index) => ({
          type: "mapAssign",
          address: board.containers[(offset + index) % BUCKETS] ?? null,
          key: encoder.encode(`t${offset + index}`),
          value: { kind: "string", value: `v${group}` },
        })),
      );
    }
    await host.folds();
    expect(await host.failed()).toEqual([]);
    expect(await unfolded(host, at)).toBeLessThan(FOLD_OPERATIONS);
    await equivalent(host, at);
  }, settings(6));
});
