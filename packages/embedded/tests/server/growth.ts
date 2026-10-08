import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test, vi } from "vitest";

import { flat, Workload, type Kind } from "../testkit/fold";
import { Host, type Address } from "../testkit/hosted";
import { settings } from "../testkit/merge/history";

vi.setConfig({ testTimeout: 1_800_000 });

/** A decade apart; `EMBEDDED_FOLD_GROWTH_LARGE=1` runs the certification's 4k and 40k groups. */
const SCALES = process.env["EMBEDDED_FOLD_GROWTH_LARGE"] === "1" ? [4_000, 40_000] : [400, 4_000];
/**
 * Entries the field holds before the history grows: enough leaves that each push already touches
 * as many as it can, so the two scales compare growth rather than the arena filling in.
 */
const STATE = 4_096;
/**
 * The kinds whose arena holds a fixed state while the history grows; sequence, text and tree keep
 * every ordering operation, and their pushes plateau instead (`tests/server/plateau.ts`).
 */
const FLAT: readonly Kind[] = ["cell", "count", "set", "map"];
/** Operations a group carries. */
const PER = 8;
/** Groups each round of drawn edits pushes. */
const BATCH = 40;

/**
 * Every push of a field's history, together, writes bytes linear in that history: the same drawn
 * edits by a drawn number of writers at 1x and 10x the groups, each applied to the arena as it
 * lands, write at most sixteen times the bytes and documents, and each push's transaction stays
 * within Convex's limits and flat. A push's writes are bounded by its group, so they stay flat while the history
 * grows; the margin over ten is the spread of the drawn edits' writes, and a quadratic path would
 * write a hundred times.
 */
async function linear(kind: Kind): Promise<void> {
  vi.useFakeTimers();
  await hegel.testAsync(async (tc) => {
    const writers = tc.draw(gs.integers({ minValue: 2, maxValue: 12 }));
    const written: { groups: number; bytes: number; documents: number }[] = [];
    for (const groups of SCALES) {
      const at: Address = { table: "projects", rowId: `projects:growth-${kind}`, field: "board" };
      const host = new Host();
      const workload = new Workload(at, kind, writers);
      await workload.seed(host, STATE);
      // The seed's pushes are not the history counted.
      const seeded = workload.pushes.length;
      for (let pushed = 0; pushed < groups; pushed += BATCH)
        await workload.tail(host, tc, BATCH * PER, BATCH);
      const history = workload.pushes.slice(seeded);
      flat(history);
      written.push({
        groups,
        bytes: history.reduce((total, cost) => total + cost.bytesWritten, 0),
        documents: history.reduce((total, cost) => total + cost.documentsWritten, 0),
      });
    }
    const [small, large] = written;
    if (small === undefined || large === undefined) throw new Error("a scale is missing");
    console.log(JSON.stringify({ kind, small, large, ratio: large.bytes / small.bytes }));
    expect(large.bytes).toBeLessThanOrEqual(16 * small.bytes);
    expect(large.documents).toBeLessThanOrEqual(16 * small.documents);
  }, settings(1));
  vi.useRealTimers();
}

test.each(FLAT)("every push of a %s field's history together writes bytes linear in it", linear);
