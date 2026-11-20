/**
 * {@link Seated}: what seating one nested call touches of a run's ledger, as `Capture.seat` walks
 * it, after the run wrote and seated `v` and `10v` rows, each before a nested call of its own.
 * Counts the map and set elements a call's write of one more row and its seat touch.
 */
import { Ledger } from "../../src/server/ledger";
import { Touches } from "./touches";
import type { Seated } from "../../../../docs/spec/mutations/nested.yaml";

const LAST = 16;

export class SeatCost {
  static run(rows: number): number {
    const ledger = new Ledger(async () => null);
    let touched = 0;
    for (let at = 0; at < rows + LAST; at += 1) {
      const touches = at < rows ? undefined : new Touches();
      ledger.track("notes", `r${at}`, false);
      ledger.write("notes", `r${at}`, "body", `v${at}`);
      for (const { table, id } of ledger.unseated(false)) ledger.seated(table, id);
      touched += touches?.count ?? 0;
      touches?.close();
    }
    return touched / LAST;
  }

  static lines(): { lines: string[]; flat: boolean } {
    const v = 200;
    const [at, atM] = [SeatCost.run(v), SeatCost.run(10 * v)];
    const pass = atM <= 2 * Math.max(at, 1);
    return {
      lines: [
        `gate ${JSON.stringify({ item: "S9", gate: "nested seat (TS)", unit: "map and set elements one nested call's write and seat touch after v rows written", n: v, m: 10 * v, at, atM, ratio: atM / Math.max(at, 1), bound: "<= 2x", pass })}`,
      ],
      flat: pass,
    };
  }
}
