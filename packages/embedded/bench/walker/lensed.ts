/**
 * {@link Positioned}: the fold work one hosted head write of a list spends (`compile.ts`'s
 * `fold.write`) at a frontier that excludes `b` and `10b` rows another writer appended past it,
 * on a fold built fresh as each hosted call builds one. The write's diff reads the writer's lens,
 * so its count is the rows the lens moves past once, never a second walk of them. Beside it, the
 * work `w` and `10w` increments of one count spend a write, two writers alternating, each at a
 * frontier excluding the other's latest row: a count's view at a frontier corrects its total by
 * the rows the frontier excludes, never by every row that wrote it.
 */
import { Writer } from "../../src/sequence/writer";
import type { Kind } from "../../src/sequence/schema";
import { Fold } from "../../src/sequence/fold/field";
import { Frontier } from "../../src/sequence/fold/frontier";
import type { Positioned } from "../../../../docs/spec/fields/merge.yaml";

const KIND: Kind = { kind: "list", item: { kind: "value" } };
const COUNTED: Kind = { kind: "map", fields: [["n", { kind: "count" }]] };
const SHOWN = 20;
const BACKLOG = 100;
const NAMES = [
  "compares",
  "steps",
  "passed",
  "walked",
  "undone",
  "redone",
  "replayed",
  "climbed",
  "sought",
  "corrected",
  "rendered",
  "excluded",
  "reheld",
  "reseated",
];

export class LensCost {
  /** The write's counters, by name, over a backlog of `rows`. */
  static spent(this: void, rows: number): Map<string, number> {
    const fold = new Fold(KIND, Fold.TOP);
    const [shown, backlog, deployment] = [
      Writer.replica("shown"),
      Writer.replica("backlog"),
      Writer.deployment(),
    ];
    let stamp = 0;
    let items: number[] = [];
    const append = (writer: Writer, counter: number): void => {
      items = [...items, items.length];
      fold.write(undefined, [writer, counter], [writer, counter], items);
      fold.settle(writer, counter, (stamp += 1));
    };
    for (let counter = 1; counter <= SHOWN; counter++) append(shown, counter);
    for (let counter = 1; counter <= rows; counter++) append(backlog, counter);
    const frontier = new Frontier([[shown, SHOWN]]);
    const head = fold.value(frontier);
    const written = Array.isArray(head) ? [...head, -1] : [-1];
    const before = [...fold.work.counters];
    fold.write(frontier, [deployment, 1], [deployment, 1], written);
    const after = fold.work.counters;
    return new Map(NAMES.map((name, at) => [name, (after[at] ?? 0) - (before[at] ?? 0)]));
  }

  /** The counters `writes` increments of one count spend, by name, summed over every write. */
  static counted(this: void, writes: number): Map<string, number> {
    const fold = new Fold(COUNTED, Fold.TOP);
    const [a, b] = [Writer.replica("a"), Writer.replica("b")];
    const before = [...fold.work.counters];
    for (let at = 0; at < writes; at++) {
      const [own, other] = at % 2 === 0 ? [a, b] : [b, a];
      const counter = (at >> 1) + 1;
      const seen = at % 2 === 0 ? counter - 2 : counter - 1;
      const named: (readonly [Writer, number])[] = [
        [own, counter - 1],
        [other, seen],
      ];
      const frontier = new Frontier(named.filter(([, through]) => through > 0));
      fold.write(frontier, [own, counter], [own, counter], { n: at === 0 ? 1 : at });
      fold.settle(own, counter, at + 1);
    }
    const after = fold.work.counters;
    return new Map(NAMES.map((name, at) => [name, (after[at] ?? 0) - (before[at] ?? 0)]));
  }

  static lines(this: void): { lines: string[]; flat: boolean } {
    const [small, big] = [LensCost.spent(BACKLOG), LensCost.spent(10 * BACKLOG)];
    const sum = (spent: Map<string, number>): number =>
      [...spent.values()].reduce((total, count) => total + count, 0);
    const parts = NAMES.flatMap((name) => {
      const [a, b] = [small.get(name) ?? 0, big.get(name) ?? 0];
      return a === 0 && b === 0 ? [] : [`${name} ${a} -> ${b}`];
    });
    const [a, b] = [sum(small), sum(big)];
    const [few, many] = [LensCost.counted(BACKLOG), LensCost.counted(10 * BACKLOG)];
    const counts = NAMES.flatMap((name) => {
      const [c, d] = [few.get(name) ?? 0, many.get(name) ?? 0];
      return c === 0 && d === 0 ? [] : [`${name} ${c} -> ${d}`];
    });
    const [c, d] = [sum(few), sum(many)];
    return {
      lines: [
        `lensed: ${BACKLOG} -> ${10 * BACKLOG} count increments, each at a frontier excluding one row: ${c} -> ${d} units (${(d / c).toFixed(2)}x, ${(c / BACKLOG).toFixed(2)} -> ${(d / (10 * BACKLOG)).toFixed(2)} a write); ${counts.join(", ")}`,
        `lensed: a hosted list write at a frontier excluding ${BACKLOG} -> ${10 * BACKLOG} rows: ${a} -> ${b} units (${(b / a).toFixed(2)}x, ${(a / BACKLOG).toFixed(2)} -> ${(b / (10 * BACKLOG)).toFixed(2)} a row); ${parts.join(", ")}`,
      ],
      flat: b / (10 * BACKLOG) <= (2 * a) / BACKLOG && d / (10 * BACKLOG) <= (2 * c) / BACKLOG,
    };
  }
}
