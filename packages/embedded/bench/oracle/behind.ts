/**
 * The `behind` product check's shape (`bench/behind.ts`) over the deployment's real call path
 * ({@link System}): a device appends `k` items to a list offline while a writer appends `n` rows
 * past the list's first chunk and lands them, then the device pushes its records in one call whose
 * every run ends after its record, each handler writing the list with an item of its own near its
 * end, a correction past the chunks its ops reach. Counts what the call spends a record at `n`
 * and `10n` rows: the further reads past its check and the component calls, each a context the
 * call's room spends (docs/spec/runtime/limits/transactions.yaml, Room), held to
 * docs/spec/fields/log.yaml, Behind: a chunk past the check is read once a call. The check's own
 * shape over the whole push path ({@link Replay.behind}: its `grow` handler, another replica's
 * appends landed under the device's records) counts the runs a record takes and the bytes the
 * call hands them a record at `n` and `10n` rows and at 8 and 80 records a call, held to
 * docs/spec/mutations/replay.yaml, Runs.
 */
import type { Value } from "convex/values";

import type { Step } from "./history";
import { type Behind as Counted, Replay } from "./replay";
import { type Metering, System } from "./system";
import type { Versions } from "./store";

const RECORDS = 10;
/** The device's records in the check's shape: a call the live check's halving left whole. */
const GROWN = 20;
const ROWS = 30;
/** The device's records on the records axis, `FEW` and `10 * FEW`. */
const FEW = 8;
/** A handler writing what the record's ops render and an insert of its own near the list's end
 * (`decodeHandler`: `more`, pick 0.409, at 0.99). */
const MORE = 0.7818;

interface Spent {
  readonly further: number;
  readonly calls: number;
  readonly records: number;
}

export class Behind implements Metering {
  #before: Versions["metered"] | undefined;
  #spent: Spent | undefined;

  constructor(private readonly probed: number) {}

  begin(_: number, spent: Versions["metered"]): void {
    this.#before = { ...spent };
  }

  end(step: number, spent: Versions["metered"], _: Value, records: number): void {
    const before = this.#before;
    if (step !== this.probed || before === undefined) return;
    this.#spent = {
      further: spent.further - before.further,
      calls: spent.calls - before.calls,
      records,
    };
  }

  /** The device's push at `rows` rows behind, or its failure. */
  static async spent(this: void, rows: number): Promise<Spent | string> {
    const steps: Step[] = [];
    for (let at = 0; at < RECORDS; at += 1)
      steps.push({ t: "write", d: 1, pick: 0.1, at: 0.3, run: MORE });
    for (let at = 0; at < rows; at += 1) steps.push({ t: "write", d: 0, pick: 0.1, at: 0.9999 });
    steps.push({ t: "push", d: 0, stale: 0 }, { t: "settle" });
    const meter = new Behind(steps.length);
    steps.push({ t: "push", d: 1, stale: 0, ahead: true }, { t: "settle" }, { t: "sync", d: 1 });
    const ran = await new System(
      { seed: 1, kind: "list", size: 20, devices: 2, steps, unstarted: false },
      false,
      meter,
    ).run();
    if (ran.failure !== undefined)
      return `${ran.failure.check} at step ${ran.failure.step}: ${ran.failure.message}`;
    return meter.#spent ?? "the device's push spent nothing";
  }

  /** Each counter a record at `n` and `10n` rows; red where one grows more than twofold. */
  static async lines(this: void): Promise<{ lines: string[]; held: boolean }> {
    const [small, large] = [await Behind.spent(ROWS), await Behind.spent(10 * ROWS)];
    if (typeof small === "string") return { lines: [`behind: ${small}`], held: false };
    if (typeof large === "string") return { lines: [`behind: ${large}`], held: false };
    const lines: string[] = [];
    let held = true;
    const [grown, grownM] = [
      await new Replay(1).behind(GROWN, ROWS),
      await new Replay(1).behind(GROWN, 10 * ROWS),
    ];
    for (const failed of [grown.failure, grownM.failure])
      if (failed !== undefined) {
        held = false;
        lines.push(`behind: grow: ${failed.check} at ${failed.step}: ${failed.message}`);
      }
    for (const counter of ["calls", "runs"] as const) {
      const [at, atM] = [grown[counter] / GROWN, grownM[counter] / GROWN];
      const pass = atM <= 2 * Math.max(at, 1 / GROWN);
      held &&= pass;
      lines.push(
        `behind: grow ${counter} a record ${at.toFixed(2)} at ${ROWS} rows -> ${atM.toFixed(2)} at ${10 * ROWS} (${GROWN} records; ${pass ? "held" : "red"})`,
      );
    }
    // Each record's handler reads the list whole, as it would in plain Convex, so the bytes a run is
    // handed of it grow with the rows. A record is handed a fixed part (its own ops, the row) and
    // some copies of the list: the copies are the slope of its handed bytes over the list's bytes
    // across rows, taken over `ROWS` to `10 * ROWS` and again over `10 * ROWS` to `100 * ROWS`; one
    // copy count grows with the rows only where the second slope exceeds twice the first.
    const grownL = await new Replay(1).behind(GROWN, 100 * ROWS);
    if (grownL.failure !== undefined) {
      held = false;
      lines.push(
        `behind: grow: ${grownL.failure.check} at ${grownL.failure.step}: ${grownL.failure.message}`,
      );
    }
    const copies = (from: Counted, to: Counted): number =>
      (to.handed - from.handed) / GROWN / Math.max(1, to.listed - from.listed);
    const [slope, slopeL] = [copies(grown, grownM), copies(grownM, grownL)];
    const pass = slopeL <= 2 * slope;
    held &&= pass;
    lines.push(
      `behind: grow handed ${(grown.handed / GROWN).toFixed(0)} B a record at ${ROWS} rows, ${(grownM.handed / GROWN).toFixed(0)} B at ${10 * ROWS}, ${(grownL.handed / GROWN).toFixed(0)} B at ${100 * ROWS}; list ${grown.listed} B, ${grownM.listed} B, ${grownL.listed} B: ${slope.toFixed(2)} copies of the list a record beyond its fixed part, then ${slopeL.toFixed(2)} (${GROWN} records; ${pass ? "held" : "red"})`,
    );
    const [few, many] = [
      await new Replay(1).behind(FEW, ROWS),
      await new Replay(1).behind(10 * FEW, ROWS),
    ];
    for (const failed of [few.failure, many.failure])
      if (failed !== undefined) {
        held = false;
        lines.push(`behind: records: ${failed.check} at ${failed.step}: ${failed.message}`);
      }
    for (const counter of ["runs", "handed"] as const) {
      const [at, atM] = [few[counter] / FEW, many[counter] / (10 * FEW)];
      const pass = atM <= 2 * Math.max(at, 1 / FEW);
      held &&= pass;
      lines.push(
        `behind: records ${counter} a record ${at.toFixed(2)} at ${FEW} records -> ${atM.toFixed(2)} at ${10 * FEW} (${ROWS} rows; ${pass ? "held" : "red"})`,
      );
    }
    for (const counter of ["further", "calls"] as const) {
      const [at, atM] = [small[counter] / small.records, large[counter] / large.records];
      const pass = atM <= 2 * Math.max(at, 1 / small.records);
      held &&= pass;
      lines.push(
        `behind: ${counter} a record ${at.toFixed(2)} at ${ROWS} rows -> ${atM.toFixed(2)} at ${10 * ROWS} (${small.records} records, runs of one; ${pass ? "held" : "red"})`,
      );
    }
    return { lines, held };
  }
}
