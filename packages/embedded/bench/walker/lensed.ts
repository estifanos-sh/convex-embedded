/**
 * {@link Positioned}: the fold work one hosted head write of a list spends (`compile.ts`'s
 * `fold.write`) at a frontier that excludes `b` and `10b` rows another writer appended past it,
 * on a fold built fresh as each hosted call builds one. The write's diff reads the writer's lens,
 * so its count is the rows the lens moves past once, never a second walk of them.
 */
import { Writer } from "../../src/sequence/id";
import type { Kind } from "../../src/sequence/schema";
import { Fold } from "../../src/sequence/fold/field";
import { Frontier } from "../../src/sequence/fold/row";
import type { Positioned } from "../../../../docs/spec/fields/merge.yaml";

const KIND: Kind = { kind: "list", item: { kind: "value" } };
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

  static lines(this: void): { lines: string[]; flat: boolean } {
    const [small, big] = [LensCost.spent(BACKLOG), LensCost.spent(10 * BACKLOG)];
    const sum = (spent: Map<string, number>): number =>
      [...spent.values()].reduce((total, count) => total + count, 0);
    const parts = NAMES.flatMap((name) => {
      const [a, b] = [small.get(name) ?? 0, big.get(name) ?? 0];
      return a === 0 && b === 0 ? [] : [`${name} ${a} -> ${b}`];
    });
    const [a, b] = [sum(small), sum(big)];
    return {
      lines: [
        `lensed: a hosted list write at a frontier excluding ${BACKLOG} -> ${10 * BACKLOG} rows: ${a} -> ${b} units (${(b / a).toFixed(2)}x, ${(a / BACKLOG).toFixed(2)} -> ${(b / (10 * BACKLOG)).toFixed(2)} a row); ${parts.join(", ")}`,
      ],
      flat: b / (10 * BACKLOG) <= (2 * a) / BACKLOG,
    };
  }
}
