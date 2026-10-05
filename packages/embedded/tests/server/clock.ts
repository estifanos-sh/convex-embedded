import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test, vi } from "vitest";

import { Writer } from "../testkit/fold";
import { Host, type Address, type Cost } from "../testkit/hosted";
import { settings } from "../testkit/merge/history";

vi.setConfig({ testTimeout: 1_800_000 });

const actor = (index: number) => (index + 1).toString(16).padStart(32, "0");

/**
 * A count of `writers` writers, one group each, folded whole; then `slice` of its writers' groups,
 * folded, measured.
 */
async function folded(writers: number, slice: number): Promise<Cost> {
  const at: Address = { table: "documents", rowId: `documents:clock-${writers}`, field: "body" };
  const host = new Host();
  const typists = Array.from(
    { length: writers },
    (_, index) => new Writer(at, "count", actor(index)),
  );
  for (const typist of typists) {
    await typist.push(host, () => [{ type: "countAdd", address: null, delta: 1n }]);
  }
  await host.fold(at);
  for (let index = 0; index < slice; index += 1) {
    const typist = typists[(index * 37) % writers];
    if (typist === undefined) throw new Error("no writer");
    await typist.push(host, () => [{ type: "countAdd", address: null, delta: -1n }]);
  }
  const [fold] = await host.fold(at);
  if (fold === undefined) throw new Error("the slice did not fold");
  return {
    queries: fold.read.queries + fold.write.queries,
    documentsRead: fold.read.documentsRead + fold.write.documentsRead,
    bytesRead: fold.read.bytesRead + fold.write.bytesRead,
    documentsWritten: fold.write.documentsWritten,
    bytesWritten: fold.write.bytesWritten,
  };
}

/**
 * A field's clock is a trie filed in pages of the branches that split in one span of actor bits:
 * placing a group opens and rewrites the pages on its actor's path alone. So one group costs a log
 * factor of the field's writers, and a slice of groups no more than that many groups each, never
 * the clock's size. Measured on a count, whose state is one sum whatever its writers, at 1x and
 * 10x writers up to the witness change bound.
 */
test("a fold places its groups on the field's clock at a log factor of its writers", async () => {
  vi.useFakeTimers();
  await hegel.testAsync(async (tc) => {
    // A fold takes a tail of at least four effects, so four is the smallest slice measured.
    const slice = tc.draw(gs.integers({ minValue: 8, maxValue: 32 }));
    const one = await folded(96, 4);
    const ten = await folded(960, 4);
    const many = await folded(960, slice);
    console.log(JSON.stringify({ slice, one, ten, many }));
    for (const key of ["queries", "bytesRead", "bytesWritten"] as const) {
      expect(ten[key], key).toBeLessThanOrEqual(2 * one[key]);
      expect(many[key], key).toBeLessThanOrEqual((slice / 4) * ten[key]);
    }
  }, settings(2));
  vi.useRealTimers();
});
