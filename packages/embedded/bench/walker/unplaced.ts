import type { Shape } from "./walked";
import { Walked } from "./walked";

interface Count {
  readonly answered: number;
  readonly ended: string;
  readonly walks: number;
  readonly alone: number;
}

/** `n` placeable records, then one built on its writer's Head'ed record: one alone run. */
export class UnplacedRun {
  static async count(n: number): Promise<Count> {
    const shape: Shape = {
      name: "typed",
      kind: { kind: "text" },
      seed: "a".repeat(64),
      next: (held, _draw, k) => {
        const text = typeof held === "string" ? held : "";
        const char = String.fromCodePoint(0x4e00 + k);
        return k === 3 || k === n + 4 ? `${text}${char}` : `${char}${text}`;
      },
    };
    const walked = await Walked.open(shape);
    await walked.push(walked.records(3), [], undefined, new Set([2]));
    await walked.fold();
    const records = walked.records(n + 1);
    const first = await walked.walk(records);
    let walks = 0;
    let alone = 0;
    for (let from = 0; from < records.length;) {
      const left = records.slice(from);
      const answered = left.length < 2 ? 0 : (walks++, (await walked.walk(left)).answered);
      if (answered < 2) {
        alone += 1;
        from += 1;
      } else from += answered;
    }
    return {
      answered: first.answered,
      ended: first.ended ?? "none",
      walks,
      alone,
    };
  }

  static async lines(): Promise<{ lines: string[]; flat: boolean }> {
    const lines: string[] = [];
    let flat = true;
    for (const n of [4, 40]) {
      const { answered, ended, walks, alone } = await UnplacedRun.count(n);
      const pass = answered === n && ended === `${n}:unplaced` && alone === 1;
      flat &&= pass;
      lines.push(
        `unplaced ${n} placeable records then one unplaced: the walk answers ${answered}, ends ${ended}; a push walks ${walks} times and runs ${alone} records alone`,
        `gate ${JSON.stringify({ item: "W3", gate: `an unplaced record ends the walk, never discards it (n=${n})`, unit: "records a push runs alone", n, m: n, at: alone, atM: alone, bound: `the walk answers ${n}, 1 alone`, pass })}`,
      );
    }
    return { lines, flat };
  }
}
