/**
 * {@link Runs}: the runs one push's `Placer.put` holds and its pages store, unsettled and settled,
 * at `n` and `10n` records of one writer, each typing one scalar or replacing the text whole.
 */
import { Fragment } from "../../src/component/sequenced/fragment";
import { EmbeddedInvariantError } from "../../src/lib/error";
import { Placer } from "../../src/component/sequenced/placed";
import { View } from "../../src/component/sequenced/view";
import { Id } from "../../src/sequence/id";
import { Writer } from "../../src/sequence/writer";
import { type Op, Row } from "../../src/sequence/fold/row";
import { Frontier } from "../../src/sequence/fold/frontier";
import type { Runs } from "../../../../docs/spec/fields/log.yaml";

interface Counts {
  placed: number;
  stored: number;
  settled: number;
}

const stored = (fragment: Fragment, floor: View): number => {
  const { body } = Fragment.encode(fragment.runs, () => true, floor.knows);
  const { r } = JSON.parse(body) as { r: unknown[] };
  return r.length;
};

export class RunsCost {
  static run(n: number, whole: boolean): Counts {
    const writer = Writer.replica(`runs-${whole ? "whole" : "typed"}`);
    const fragment = Fragment.load([]);
    for (let counter = 1; counter <= n; counter++) {
      const view = new View([[writer.hex, counter - 1]]);
      const first = new Id(writer, counter - 1);
      const text = counter % 2 === 0 ? "b" : "a";
      const replaced = whole ? fragment.at(0, view.knows) : undefined;
      const left = whole || counter === 1 ? undefined : fragment.at(counter - 2, view.knows);
      const right = fragment.next(left, view.knows);
      const side = left === undefined && right !== undefined ? "left" : "right";
      const ops: Op[] = [{ path: [], form: { kind: "insert", left, right, side, first, text } }];
      if (replaced !== undefined)
        ops.push({ path: [], form: { kind: "delete", first: replaced, last: replaced } });
      const row = new Row(writer, counter, counter, new Frontier([[writer, counter - 1]]), ops);
      for (const [index, op] of ops.entries()) Placer.put(fragment, { op, row, index });
    }
    const [text] = fragment.render(new View([[writer.hex, n]]).knows);
    const expected = whole ? (n % 2 === 0 ? "b" : "a") : "ab".repeat(n).slice(0, n);
    if (text !== expected)
      throw new EmbeddedInvariantError(`runs: the text renders ${text.slice(0, 40)}`);
    return {
      placed: fragment.runs.length,
      stored: stored(fragment, new View()),
      settled: stored(fragment, new View([[writer.hex, n]])),
    };
  }

  static lines(): { lines: string[]; flat: boolean } {
    const n = 200;
    const lines: string[] = [];
    let flat = true;
    for (const whole of [false, true]) {
      const [small, large] = [RunsCost.run(n, whole), RunsCost.run(10 * n, whole)];
      for (const [name, unit] of [
        ["placed", "runs a push's placing holds"],
        ["stored", "runs its pages store, unsettled"],
        ["settled", "runs its pages store, settled"],
      ] as const) {
        const [at, atM] = [small[name], large[name]];
        const pass = atM <= 2 * Math.max(at, 1);
        flat &&= pass;
        lines.push(
          `gate ${JSON.stringify({ item: "R1", gate: `runs ${whole ? "replaced" : "typed"} ${name} (TS)`, unit, n, m: 10 * n, at, atM, bound: "<= 2x", pass })}`,
        );
      }
    }
    return { lines, flat };
  }
}
