/**
 * The `behind` product check's shape (`bench/behind.ts`) over the deployment's real call path
 * ({@link System}): a device appends `k` items to a list offline while a writer appends `n` rows
 * past the list's first chunk and lands them, then the device pushes its records in one call whose
 * every run ends after its record, each handler writing the list with an item of its own near its
 * end, a correction past the chunks its ops reach. Counts what the call spends a record at `n`
 * and `10n` rows: the further reads past its check and the component calls, each a context the
 * call's room spends (docs/spec/runtime/limits/transactions.yaml, Room), held to
 * docs/spec/fields/log.yaml, Behind: a chunk past the check is read once a call.
 */
import type { Value } from "convex/values";

import type { Step } from "./history";
import { type Metering, System } from "./system";
import type { Versions } from "./store";

const RECORDS = 10;
const ROWS = 30;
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
