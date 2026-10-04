import * as hegel from "@hegeldev/hegel";
import { expect, test, vi } from "vitest";

import { flat, Workload } from "../testkit/fold";
import { Host, type Address } from "../testkit/hosted";
import { settings } from "../testkit/merge/history";

vi.setConfig({ testTimeout: 1_800_000 });

/**
 * Groups the history grows to: 2k in the server lane, and the 8k the cost lane certifies at
 * (`EMBEDDED_FOLD_PLATEAU_GROUPS`).
 */
const GROUPS = Number(process.env["EMBEDDED_FOLD_PLATEAU_GROUPS"] ?? 2_000);
/** The span each comparison averages over: the last tenth before half the history, and before all. */
const SLICE = GROUPS / 10;
/** Entries the field holds before the history grows, as the linear law's. */
const STATE = 4_096;
const WRITERS = 3;
/** Operations a group carries. */
const PER = 8;
/** Groups pushed between scheduled folds. */
const BATCH = 40;

/**
 * A sequence, text or tree field keeps every ordering operation in its arena, so by the merge law
 * its arena grows with its history: a fold's slice reaches more distinct leaves as the history
 * grows until each key it touches has one of its own, and from there what a fold reads and writes
 * plateaus. Three writers' drawn edits folded as scheduled: every fold stays flat, and the bytes a
 * fold reads and writes, on average over the last tenth of the history, stay within twice those
 * over the tenth before its midpoint (traced to 8k groups: sequence 1.29x read and 1.15x written,
 * text 1.37x and 1.22x, tree 1.06x and 0.93x).
 */
test.each(["sequence", "text", "tree"] as const)(
  "a %s field's folds plateau in the bytes they read and write as its history grows",
  async (kind) => {
    vi.useFakeTimers();
    await hegel.testAsync(async (tc) => {
      const at: Address = { table: "projects", rowId: `projects:plateau-${kind}`, field: "board" };
      const host = new Host();
      const workload = new Workload(at, kind, WRITERS);
      await workload.seed(host, STATE);
      await host.fold(at);
      const slices = {
        middle: { folds: 0, read: 0, written: 0 },
        end: { folds: 0, read: 0, written: 0 },
      };
      for (let pushed = 0; pushed < GROUPS; pushed += BATCH) {
        await workload.tail(host, tc, BATCH * PER, BATCH);
        const end = pushed + BATCH;
        const slice =
          end > GROUPS / 2 - SLICE && end <= GROUPS / 2
            ? slices.middle
            : end > GROUPS - SLICE
              ? slices.end
              : undefined;
        for (const execution of await host.fold(at)) {
          flat([execution.read, execution.write]);
          if (slice === undefined) continue;
          slice.folds += 1;
          slice.read += execution.read.bytesRead;
          slice.written += execution.write.bytesWritten;
        }
      }
      const mean = (slice: { folds: number; read: number; written: number }) => {
        if (slice.folds === 0) throw new Error("a slice folded nothing");
        return { read: slice.read / slice.folds, written: slice.written / slice.folds };
      };
      const [middle, end] = [mean(slices.middle), mean(slices.end)];
      console.log(JSON.stringify({ kind, groups: GROUPS, middle, end }));
      expect(end.written).toBeLessThanOrEqual(2 * middle.written);
      expect(end.read).toBeLessThanOrEqual(2 * middle.read);
    }, settings(1));
    vi.useRealTimers();
  },
);
