import { Handed } from "../../src/component/sequenced/handed";
import { Bases, type RecordField } from "../../src/server/bases";
import type { Runs } from "../../../../docs/spec/mutations/replay.yaml";

/** A run's handed tails, counting what a record reads of them. */
class Counted extends Map<string, Handed> {
  visited = 0;

  override get(key: string): Handed | undefined {
    this.visited += 1;
    return super.get(key);
  }

  override *entries(): MapIterator<[string, Handed]> {
    for (const entry of super.entries()) {
      this.visited += 1;
      yield entry;
    }
  }

  override [Symbol.iterator](): MapIterator<[string, Handed]> {
    return this.entries();
  }
}

/** {@link Runs}: what one behind record's catching up reads of a run's tails, at n and 10n refs. */
export class CaughtCost {
  static async run(refs: number): Promise<number> {
    const handed = new Counted();
    for (let at = 0; at < refs; at += 1) handed.set(`notes:${at}:plain`, new Handed());
    const empty = new ArrayBuffer(0);
    const own: RecordField = {
      table: "notes",
      rowId: "0",
      field: "plain",
      ref: "notes:0:plain",
      after: empty,
      row: empty,
      ranged: false,
    };
    const tail = new Handed().wire;
    const ctx = {
      meta: { getSnapshotTs: () => 1n },
      runQuery: async () => ({
        fields: [
          {
            tail,
            started: true,
            cuts: [],
            full: false,
            unstated: false,
            lagged: false,
            below: false,
            rendered: [],
          },
        ],
      }),
    };
    const installation = { component: { fields: { view: "view" } }, kinds: new Map() };
    const stubs: object = { ctx, installation };
    const bases = new Bases(
      Reflect.get(stubs, "ctx"),
      Reflect.get(stubs, "installation"),
      [own],
      [],
      new Set(),
      async (_table, _field, value) => value,
      (_table, _field, value) => ({ value, ids: [] }),
      () => undefined,
      async () => null,
      [],
      [],
      { rows: [], seen: [], behind: true },
      async () => handed,
    );
    await bases.rendered([own]);
    return handed.visited;
  }

  /** {@link Delta}: the rows a tail sends once merged again with the base it was handed. */
  static sent(rows: number): number {
    const base = new Handed().wire;
    const held = {
      ...base,
      rows: Array.from({ length: rows }, (_, at) => ({
        row: new ArrayBuffer(0),
        ts: BigInt(at + 1),
        seq: 0,
      })),
    };
    return new Handed(held).merge(held).wire.rows.length;
  }

  static async lines(): Promise<{ lines: string[]; flat: boolean }> {
    const n = 200;
    const [at, atM] = [await CaughtCost.run(n), await CaughtCost.run(10 * n)];
    const caught = atM <= 2 * Math.max(at, 1);
    const [rows, rowsM] = [CaughtCost.sent(n), CaughtCost.sent(10 * n)];
    const sent = rows === n && rowsM === 10 * n;
    return {
      lines: [
        `gate ${JSON.stringify({ item: "C1", gate: "run caught (TS)", unit: "handed tails a behind record visits catching up", n, m: 10 * n, at, atM, bound: "<= 2x", pass: caught })}`,
        `gate ${JSON.stringify({ item: "C1", gate: "run caught rows (TS)", unit: "rows a tail sends merged again with its base of n rows", n, m: 10 * n, at: rows, atM: rowsM, bound: "= n", pass: sent })}`,
      ],
      flat: caught && sent,
    };
  }
}
