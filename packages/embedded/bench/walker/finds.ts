/**
 * {@link Intervals}, {@link Marks}: the linear searches the fold's placing and a text's cuts make,
 * counted as the elements `Array.prototype.find` visits while one `Placer.open` places `u` and
 * `10u` single-character units of one writer, each to the left of the one before it, and one
 * `applyCuts` of a cut into `m` and `10m` mark stretches.
 */
import { applyCuts } from "../../src/component/sequenced/cut";
import { Placer, type Unit } from "../../src/component/sequenced/placed";
import { Id } from "../../src/sequence/id";
import { Writer } from "../../src/sequence/writer";
import { Row } from "../../src/sequence/fold/row";
import { Frontier } from "../../src/sequence/fold/frontier";
import type { Ids } from "../../src/component/sequenced/ids";
import type { Tree } from "../../src/component/sequenced/tree";
import type { Intervals } from "../../../../docs/spec/fields/log.yaml";
import type { Marks } from "../../../../docs/spec/fields/conflicts.yaml";

/** {@link Intervals} */
class Stop extends Error {}

/** Counts the elements `find` visits while `run` runs. */
const finding = async (run: () => unknown): Promise<number> => {
  const find = Array.prototype.find;
  let visited = 0;
  Array.prototype.find = function counted(
    this: unknown[],
    predicate: (...args: [unknown, number, unknown[]]) => unknown,
  ) {
    return find.call(this, (...args: [unknown, number, unknown[]]) => {
      visited += 1;
      return predicate(...args);
    });
  };
  try {
    await run();
  } catch (error) {
    if (!(error instanceof Stop)) throw error;
  } finally {
    Array.prototype.find = find;
  }
  return visited;
};

export class FindCost {
  static async minter(units: number): Promise<number> {
    const writer = Writer.replica("typist");
    const row = new Row(writer, 1, 1, new Frontier([]), []);
    const typed: Unit[] = Array.from({ length: units }, (_, at) => ({
      op: {
        path: [],
        form: {
          kind: "insert",
          first: new Id(writer, at),
          left: at > 0 ? new Id(writer, at - 1) : undefined,
          right: undefined,
          side: "right",
          text: "x",
        },
      },
      row,
      index: 0,
      at: { ts: BigInt(at + 1), seq: 0 },
    }));
    const ids = { key: async () => "k" } as unknown as Ids;
    const tree = {
      descend: async () => {
        throw new Stop();
      },
    } as unknown as Tree;
    return await finding(() => Placer.open(ids, tree, typed));
  }

  static async marks(stretches: number): Promise<number> {
    const marks = Array.from({ length: stretches }, (_, at) => ({
      from: 2 * at,
      to: 2 * at + 1,
      key: "bold",
      value: true,
    }));
    const value = { text: "a".repeat(2 * stretches), marks };
    const cut = {
      kind: "text" as const,
      path: [],
      rich: true,
      offset: stretches,
      unit: stretches,
      before: "",
      after: "x",
      removed: 0,
    };
    return await finding(() => applyCuts(value, [cut]));
  }

  static async lines(): Promise<{ lines: string[]; flat: boolean }> {
    const lines: string[] = [];
    let flat = true;
    const cases: [string, string, string, number, (n: number) => Promise<number>][] = [
      [
        "G6",
        "placing minter (TS)",
        "elements `find` visits in one Placer.open of u typed units",
        200,
        (n) => FindCost.minter(n),
      ],
      [
        "G7",
        "cut marks (TS)",
        "elements `find` visits in one cut of m mark stretches",
        100,
        (n) => FindCost.marks(n),
      ],
    ];
    for (const [item, gate, unit, n, run] of cases) {
      const [at, atM] = [await run(n), await run(10 * n)];
      const pass = atM <= 20 * Math.max(at, 1);
      flat &&= pass;
      lines.push(
        `gate ${JSON.stringify({ item, gate, unit, n, m: 10 * n, at, atM, ratio: atM / Math.max(at, 1), bound: "<= 20x", pass })}`,
      );
    }
    return { lines, flat };
  }
}
