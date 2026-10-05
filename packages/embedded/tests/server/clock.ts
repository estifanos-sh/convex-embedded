import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test, vi } from "vitest";

import { Writer } from "../testkit/fold";
import { Host, type Address, type Cost } from "../testkit/hosted";
import { settings } from "../testkit/merge/history";

vi.setConfig({ testTimeout: 1_800_000 });

const actor = (index: number) => (index + 1).toString(16).padStart(32, "0");

/**
 * A count of `writers` writers, one group each; then `slice` of its writers' groups, each push
 * measured and summed.
 */
async function pushed(writers: number, slice: number): Promise<Cost> {
  const at: Address = { table: "documents", rowId: `documents:clock-${writers}`, field: "body" };
  const host = new Host();
  const typists = Array.from(
    { length: writers },
    (_, index) => new Writer(at, "count", actor(index)),
  );
  for (const typist of typists) {
    await typist.push(host, () => [{ type: "countAdd", address: null, delta: 1n }]);
  }
  const spent: Cost = {
    queries: 0,
    documentsRead: 0,
    bytesRead: 0,
    documentsWritten: 0,
    bytesWritten: 0,
  };
  for (let index = 0; index < slice; index += 1) {
    const typist = typists[(index * 37) % writers];
    if (typist === undefined) throw new Error("no writer");
    const { cost } = await typist.push(host, () => [
      { type: "countAdd", address: null, delta: -1n },
    ]);
    for (const key of Object.keys(spent) as (keyof Cost)[]) spent[key] += cost[key];
  }
  return spent;
}

/**
 * A field's clock is a trie filed in pages of the branches that split in one span of actor bits:
 * a push places its group by opening and rewriting the pages on its actor's path alone. So one
 * push costs a log factor of the field's writers, and a run of pushes no more than that each,
 * never the clock's size. Measured on a count, whose state is one sum whatever its writers, at 1x and
 * 10x writers up to the witness change bound.
 */
test("a push places its group on the field's clock at a log factor of its writers", async () => {
  vi.useFakeTimers();
  await hegel.testAsync(async (tc) => {
    const slice = tc.draw(gs.integers({ minValue: 8, maxValue: 32 }));
    const one = await pushed(96, 4);
    const ten = await pushed(960, 4);
    const many = await pushed(960, slice);
    console.log(JSON.stringify({ slice, one, ten, many }));
    for (const key of ["queries", "bytesRead", "bytesWritten"] as const) {
      expect(ten[key], key).toBeLessThanOrEqual(2 * one[key]);
      // Each push of the run costs what one of the four did, its path a page deeper at most.
      expect(many[key], key).toBeLessThanOrEqual((slice / 4) * ten[key] * 1.25);
    }
  }, settings(2));
  vi.useRealTimers();
});
