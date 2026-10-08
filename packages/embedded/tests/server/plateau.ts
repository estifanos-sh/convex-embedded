import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test, vi } from "vitest";

import { flat, Workload } from "../testkit/fold";
import { Host, type Address } from "../testkit/hosted";
import { settings } from "../testkit/merge/history";

vi.setConfig({ testTimeout: 1_800_000 });

/**
 * Groups the history grows to: 2k in the server lane, and the 8k the cost lane certifies at
 * (`EMBEDDED_PLATEAU_GROUPS`).
 */
const GROUPS = Number(process.env["EMBEDDED_PLATEAU_GROUPS"] ?? 2_000);
/**
 * The span each comparison averages over: the twentieth ending an eighth into the history, and the
 * last twentieth, so the two stand eight times apart in history.
 */
const SLICE = GROUPS / 20;
/** Entries the field holds before the history grows, as the linear law's. */
const STATE = 4_096;
/** Operations a group carries. */
const PER = 8;
/** Groups each round of drawn edits pushes. */
const BATCH = 40;

/**
 * A sequence, text or tree field keeps every ordering operation in its arena, so by the merge law
 * its arena grows with its history: a push reaches more distinct leaves as the history grows until
 * each key it touches has one of its own, and from there what a push reads and writes plateaus.
 * A drawn number of writers' drawn edits, each applied as it lands: every push stays flat, and the
 * bytes a push reads and writes, on average over the last twentieth of the history, stay within
 * twice those over the twentieth ending an eighth into it, eight times less history.
 */
test.each(["sequence", "text", "tree"] as const)(
  "a %s field's pushes plateau in the bytes they read and write as its history grows",
  async (kind) => {
    vi.useFakeTimers();
    await hegel.testAsync(async (tc) => {
      const at: Address = { table: "projects", rowId: `projects:plateau-${kind}`, field: "board" };
      const host = new Host();
      const workload = new Workload(at, kind, tc.draw(gs.integers({ minValue: 2, maxValue: 12 })));
      await workload.seed(host, STATE);
      const slices = {
        early: { pushes: 0, read: 0, written: 0 },
        end: { pushes: 0, read: 0, written: 0 },
      };
      for (let pushed = 0; pushed < GROUPS; pushed += BATCH) {
        const before = workload.pushes.length;
        await workload.tail(host, tc, BATCH * PER, BATCH);
        const end = pushed + BATCH;
        const slice =
          end > GROUPS / 8 - SLICE && end <= GROUPS / 8
            ? slices.early
            : end > GROUPS - SLICE
              ? slices.end
              : undefined;
        const round = workload.pushes.slice(before);
        flat(round);
        if (slice === undefined) continue;
        for (const cost of round) {
          slice.pushes += 1;
          slice.read += cost.bytesRead;
          slice.written += cost.bytesWritten;
        }
      }
      const mean = (slice: { pushes: number; read: number; written: number }) => {
        if (slice.pushes === 0) throw new Error("a slice pushed nothing");
        return { read: slice.read / slice.pushes, written: slice.written / slice.pushes };
      };
      const [early, end] = [mean(slices.early), mean(slices.end)];
      console.log(JSON.stringify({ kind, groups: GROUPS, early, end }));
      expect(end.written).toBeLessThanOrEqual(2 * early.written);
      expect(end.read).toBeLessThanOrEqual(2 * early.read);
    }, settings(1));
    vi.useRealTimers();
  },
);
