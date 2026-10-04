import * as hegel from "@hegeldev/hegel";
import { expect, test, vi } from "vitest";

import { flat, Workload, type Kind } from "../testkit/fold";
import { Host, type Address } from "../testkit/hosted";
import { settings } from "../testkit/merge/history";

vi.setConfig({ testTimeout: 1_800_000 });

/** A decade apart; `EMBEDDED_FOLD_GROWTH_LARGE=1` runs the certification's 4k and 40k groups. */
const SCALES = process.env["EMBEDDED_FOLD_GROWTH_LARGE"] === "1" ? [4_000, 40_000] : [400, 4_000];
/**
 * Entries the field holds before the history grows: enough leaves that each fold's slice already
 * touches as many as it can, so the two scales compare growth rather than the arena filling in.
 */
const STATE = 4_096;
const WRITERS = 3;
/** The kinds whose folds stay flat as the history grows; sequence, text and tree do not yet. */
const FLAT: readonly Kind[] = ["cell", "count", "set", "map"];
/** Operations a group carries. */
const PER = 8;
/** Groups pushed between scheduled folds. */
const BATCH = 40;

/**
 * Every fold of a field's history, together, writes bytes linear in that history: the same drawn
 * edits by three writers at 1x and 10x the groups, folded as scheduled while they arrive, write
 * at most sixteen times the bytes and documents, and each fold's transaction stays within Convex's
 * limits and flat. A fold's writes are bounded by its slice, so they stay flat while the history
 * grows (traced to 8k groups); the margin over ten is the spread of the drawn edits' writes over
 * a few folds, and a quadratic path would write a hundred times.
 */
async function linear(kind: Kind): Promise<void> {
  vi.useFakeTimers();
  await hegel.testAsync(async (tc) => {
    const written: { groups: number; bytes: number; documents: number; folds: number }[] = [];
    for (const groups of SCALES) {
      const at: Address = { table: "projects", rowId: `projects:growth-${kind}`, field: "board" };
      const host = new Host();
      const workload = new Workload(at, kind, WRITERS);
      await workload.seed(host, STATE);
      // The seed folds before the history is counted.
      await host.fold(at);
      let bytes = 0;
      let documents = 0;
      let folds = 0;
      for (let pushed = 0; pushed < groups; pushed += BATCH) {
        await workload.tail(host, tc, BATCH * PER, BATCH);
        for (const execution of await host.fold(at)) {
          flat([execution.read, execution.write]);
          bytes += execution.write.bytesWritten;
          documents += execution.write.documentsWritten;
          folds += 1;
        }
      }
      written.push({ groups, bytes, documents, folds });
    }
    const [small, large] = written;
    if (small === undefined || large === undefined) throw new Error("a scale is missing");
    console.log(JSON.stringify({ kind, small, large, ratio: large.bytes / small.bytes }));
    expect(large.folds).toBeLessThanOrEqual(11 * small.folds);
    expect(large.bytes).toBeLessThanOrEqual(16 * small.bytes);
    expect(large.documents).toBeLessThanOrEqual(16 * small.documents);
  }, settings(1));
  vi.useRealTimers();
}

test.each(FLAT)("every fold of a %s field's history together writes bytes linear in it", linear);

/**
 * Red: a sequence or text fold reads more index ranges and writes more bytes as the history grows
 * (one execution past `flat`'s 1,056 ranges), and a tree's folds write 18x at 10x the history.
 */
test.each(["sequence", "text", "tree"] as const)(
  "every fold of a %s field's history together writes bytes linear in it",
  linear,
);
