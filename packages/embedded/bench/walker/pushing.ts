import { Mutation } from "../../src/server/mutation";
import type { Tail } from "../../../../docs/spec/fields/log.yaml";

/** {@link Tail}: the tail rows one `fields.push` of a run carries for k records naming one list. */
export class PushingCost {
  static rows(records: number): number {
    const tail = {
      covered: new ArrayBuffer(0),
      fixed: new ArrayBuffer(0),
      shown: new ArrayBuffer(0),
      rows: Array.from({ length: records }, (_, at) => ({
        row: new ArrayBuffer(0),
        ts: BigInt(at + 1),
        seq: 0,
      })),
    };
    const run = Array.from({ length: records }, () => ({
      tails: [{ field: "kinds:0:nested", tail }],
    }));
    return Mutation.pushing(run).tails.reduce((sum, { tail: held }) => sum + held.rows.length, 0);
  }

  static lines(): { lines: string[]; flat: boolean } {
    const n = 64;
    const [at, atM] = [PushingCost.rows(n), PushingCost.rows(10 * n)];
    const pass = atM <= 10 * at;
    return {
      lines: [
        `gate ${JSON.stringify({ item: "N2", gate: "run push tails (TS)", unit: "tail rows one fields.push carries for k records on one list past k logged", n, m: 10 * n, at, atM, bound: "<= 10x", pass })}`,
      ],
      flat: pass,
    };
  }
}
