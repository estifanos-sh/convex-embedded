import type { Value } from "convex/values";

import { FirstTail } from "./firsttail";
import { Shapes } from "./shapes";
import { Visits } from "./visits";
import { Handed } from "../../src/component/sequenced/handed";
import {
  type Draw,
  digested,
  type Paths,
  type Pushed,
  type Shape,
  Walked,
  type Written,
} from "./walked";

interface Plan {
  readonly shape: Shape;
  readonly calls?: number;
  readonly length?: number;
  readonly before?: (walked: Walked, draw: Draw) => Promise<void>;
  readonly lacked?: boolean;
  readonly between?: (walked: Walked, draw: Draw) => Promise<void>;
  readonly within?: (walked: Walked, draw: Draw) => Promise<void>;
  readonly groups?: number;
  readonly headed?: boolean;
}

interface Tally {
  records: number;
  pairs: number;
  unequal: number;
  chained: number;
  groups: number;
  first?: string;
  readonly problems: string[];
}

const hostDraw = (): Draw => {
  let seed = 99_991;
  return (below) => (seed = (Math.imul(seed, 1103515245) + 12345) >>> 0) % below;
};

const rows = async (
  walked: Walked,
  count: number,
  next: (held: Value, k: number) => Value,
): Promise<void> => {
  for (let k = 0; k < count; k++) await walked.hosting((held) => next(held, k));
};

export class WalkParity {
  static async arm(plan: Plan): Promise<Tally> {
    const { shape, calls = 4, length = 50 } = plan;
    const walked = await Walked.open(shape);
    const draw = hostDraw();
    const tally: Tally = { records: 0, pairs: 0, unequal: 0, chained: 0, groups: 0, problems: [] };
    if (plan.before !== undefined) {
      await plan.before(walked, draw);
      await walked.fold();
      if (plan.lacked !== true) walked.learn();
    }
    for (let call = 0; call < calls; call++) {
      if (call > 0 && plan.between !== undefined) {
        await plan.between(walked, draw);
        walked.learn();
      }
      const records: Written[] = [];
      if (plan.within === undefined) records.push(...walked.records(length, plan.headed));
      else {
        records.push(...walked.records(length / 2));
        await plan.within(walked, draw);
        walked.learn();
        records.push(...walked.records(length - length / 2));
      }
      const visits = new Visits();
      const paths = await walked.answer(records, true, visits);
      tally.groups = Math.max(tally.groups, visits.groups);
      WalkParity.#compare(tally, records.length, paths, `call ${call}`);
      await walked.push(records);
      await walked.fold();
    }
    if (plan.groups !== undefined && tally.groups < plan.groups)
      tally.problems.push(`a walk loaded ${tally.groups} groups, not ${plan.groups}`);
    tally.problems.push(...walked.mismatches);
    return tally;
  }

  static #compare(this: void, tally: Tally, records: number, paths: Paths, call: string): void {
    tally.records += records;
    for (const [path, ended] of Object.entries(paths.ended))
      tally.problems.push(`${call}: the ${path} path ended ${ended}`);
    if (paths.walk.length !== records || paths.view.length !== records)
      tally.problems.push(
        `${call}: walk answered ${paths.walk.length}, view ${paths.view.length} of ${records}`,
      );
    if (paths.view.length > 0 && paths.first.walk !== paths.first.view) {
      tally.unequal += 1;
      tally.first ??= `${call} record 0: the walk renders the row ${paths.first.walk.slice(0, 80)}, its view ${paths.first.view.slice(0, 80)}`;
    }
    for (const [at, walkedAt] of paths.walk.entries()) {
      const viewedAt = paths.view[at];
      if (viewedAt === undefined) break;
      tally.pairs += 1;
      if (walkedAt.chained) tally.chained += 1;
      if (walkedAt.base === viewedAt.base && walkedAt.through === viewedAt.through) continue;
      tally.unequal += 1;
      tally.first ??= `${call} record ${at}: base ${walkedAt.base === viewedAt.base ? "equal" : "differs"}, faithful ${walkedAt.through === viewedAt.through ? "equal" : "differs"}`;
    }
  }

  static async rendered(runs: number, stated: boolean, folded: boolean): Promise<Tally> {
    const [together, apart] = [await Walked.open(Shapes.text), await Walked.open(Shapes.text)];
    const tally: Tally = { records: 0, pairs: 0, unequal: 0, chained: 0, groups: 0, problems: [] };
    const tailed = (answers: Pushed["answers"]): string => {
      let digest = "none";
      for (const { rendered, tails } of answers) {
        for (const each of rendered) digest = each.digest ?? digest;
        digest = new Handed().merge(tails[0]?.tail ?? new Handed().wire).wire.digest ?? digest;
      }
      return digest;
    };
    for (let run = 0; run < runs; run++) {
      const states: string[][] = [];
      for (const walked of [together, apart]) {
        const records = walked.records(4);
        const paths = await walked.answer(records, true);
        if (walked === together) WalkParity.#compare(tally, records.length, paths, `run ${run}`);
        const cuts = paths.rendered[2];
        if (cuts === undefined) {
          tally.problems.push(`run ${run}: the third record's view rendered nothing`);
          return tally;
        }
        const rendering = { at: 2, cuts, stated };
        const answers: Pushed["answers"] = [];
        if (walked === together)
          answers.push(...(await walked.push(records, paths.handed, rendering)).answers);
        else
          for (const [at, record] of records.entries()) {
            const alone = at === 2 ? { ...rendering, at: 0 } : undefined;
            answers.push(...(await walked.push([record], [paths.handed[at]], alone)).answers);
          }
        const field = await walked.digest();
        if (folded || run === runs - 1) await walked.fold();
        states.push([tailed(answers), field, digested(walked.stored)]);
      }
      const [one, each] = states;
      for (const [index, name] of [
        "tail digest its answers leave",
        "field digest",
        "folded value",
      ].entries()) {
        if (one?.[index] === each?.[index]) continue;
        tally.unequal += 1;
        tally.first ??= `run ${run}: the ${name} is ${one?.[index]} in one call, ${each?.[index]} one call each`;
      }
    }
    tally.problems.push(...together.mismatches, ...apart.mismatches);
    return tally;
  }

  static async headed(runs: number): Promise<Tally> {
    const tally: Tally = { records: 0, pairs: 0, unequal: 0, chained: 0, groups: 0, problems: [] };
    for (let run = 0; run < runs; run++) {
      const values: string[] = [];
      for (const together of [true, false]) {
        const walked = await Walked.open(Shapes.text);
        let seed = 99_991 + run;
        const draw: Draw = (below) => (seed = (Math.imul(seed, 1103515245) + 12345) >>> 0) % below;
        const shown = walked.records(2 + (run % 4));
        const viewed = await walked.answer(shown, true);
        const last = shown.length - 1;
        const cuts = viewed.rendered[last];
        if (cuts === undefined) {
          tally.problems.push(`run ${run}: the last record's view rendered nothing`);
          return tally;
        }
        await walked.push(shown, viewed.handed, { at: last, cuts, stated: false });
        await rows(walked, 1 + (run % 3), (held, k) => Shapes.inserted(held, draw, k));
        const records = walked.records(2);
        if (together)
          await walked.push(
            records,
            async (ctx, snapshot) => [
              await FirstTail.sent(
                walked.shape.kind,
                walked.stored,
                await walked.first(ctx, snapshot, records),
              ),
            ],
            undefined,
            new Set([1]),
          );
        else {
          const [merge, head] = records;
          if (merge !== undefined) await walked.push([merge]);
          if (head !== undefined) await walked.push([head], [], undefined, new Set([0]));
        }
        values.push(await walked.digest());
        tally.records += shown.length + records.length;
      }
      tally.pairs += 1;
      if (values[0] === values[1]) continue;
      tally.unequal += 1;
      tally.first ??= `run ${run}: a head compiled beside a merge in one call leaves the field ${values[0]?.slice(0, 12)}, each alone ${values[1]?.slice(0, 12)}`;
    }
    return tally;
  }

  static async lines(only?: string): Promise<{ lines: string[]; flat: boolean }> {
    const arms: [string, () => Promise<Tally>][] = [
      ["text", async () => await WalkParity.arm({ shape: Shapes.text })],
      ["edits", async () => await WalkParity.arm({ shape: Shapes.edits })],
      ["rich", async () => await WalkParity.arm({ shape: Shapes.rich })],
      ["keyed", async () => await WalkParity.arm({ shape: Shapes.keyed })],
      [
        "text behind a drain",
        async () =>
          await WalkParity.arm({
            shape: Shapes.text,
            before: async (walked, draw) => {
              for (let c = 2; c <= 4; c++)
                await walked.hosting(() => String.fromCodePoint(0x62 + c).repeat(4_097 + c));
              await rows(walked, 200, (held, k) => Shapes.inserted(held, draw, k));
            },
            lacked: true,
          }),
      ],
      [
        "another writer's rows within a run",
        async () =>
          await WalkParity.arm({
            shape: Shapes.edits,
            within: async (walked, draw) =>
              await rows(walked, 3, (held, k) =>
                k % 2 === 0 ? Shapes.deleted(held, draw, k) : Shapes.inserted(held, draw, k),
              ),
          }),
      ],
      [
        "another writer's rows between runs",
        async () =>
          await WalkParity.arm({
            shape: Shapes.edits,
            between: async (walked, draw) =>
              await rows(walked, 3, (held, k) =>
                k % 2 === 0 ? Shapes.deleted(held, draw, k) : Shapes.inserted(held, draw, k),
              ),
          }),
      ],
      [
        "another writer's marks and deletes",
        async () =>
          await WalkParity.arm({
            shape: Shapes.rich,
            between: async (walked, draw) =>
              await rows(walked, 2, (held, k) =>
                k === 0 ? Shapes.italic(held, draw) : Shapes.deleted(held, draw, k),
              ),
            within: async (walked, draw) =>
              await rows(walked, 1, (held) => Shapes.italic(held, draw)),
          }),
      ],
      [
        "a removed root",
        async () =>
          await WalkParity.arm({
            shape: Shapes.text,
            before: async (walked) => await rows(walked, 1, () => null),
          }),
      ],
      [
        "a record whose frontier lacks its writer's last row",
        async () => await WalkParity.arm({ shape: Shapes.text, headed: true }),
      ],
      ["a list", async () => await WalkParity.arm({ shape: Shapes.list })],
      ["a count", async () => await WalkParity.arm({ shape: Shapes.count })],
      ["a cell", async () => await WalkParity.arm({ shape: Shapes.cell })],
      [
        "a paged text in groups",
        async () => await WalkParity.arm({ shape: Shapes.paged, groups: 2 }),
      ],
      ["a later record of a rendering run", async () => await WalkParity.rendered(50, false, true)],
      [
        "a later record of a run whose render states its digest",
        async () => await WalkParity.rendered(50, true, true),
      ],
      [
        "a later record of a run whose render states its digest, over an unfolded log",
        async () => await WalkParity.rendered(50, true, false),
      ],
      [
        "a head after a merge in one run, another writer ahead",
        async () => await WalkParity.headed(200),
      ],
    ];
    const lines: string[] = [];
    let flat = true;
    for (const [name, run] of arms) {
      if (only !== undefined && name !== only) continue;
      const tally = await run().catch((error: unknown): Tally => ({
        records: 0,
        pairs: 0,
        unequal: 0,
        chained: 0,
        groups: 0,
        problems: [`threw ${error instanceof Error ? error.message : String(error)}`],
      }));
      const pass = tally.unequal === 0 && tally.problems.length === 0 && tally.records >= 200;
      flat &&= pass;
      lines.push(
        `walk parity ${name}: ${tally.records} records, ${tally.pairs} pairs, ${tally.unequal} unequal, ${tally.chained} chained, at most ${tally.groups} page groups a walk${tally.first === undefined ? "" : `; first: ${tally.first}`}`,
        ...tally.problems.slice(0, 5).map((problem) => `walk parity ${name}: ${problem}`),
        `gate ${JSON.stringify({ item: "W2", gate: `walk parity ${name} (TS)`, unit: "pairs compared, then unequal pairs and mismatches", n: tally.pairs, m: tally.pairs, at: tally.pairs, atM: tally.unequal + tally.problems.length, bound: "0 unequal, no mismatch", pass })}`,
      );
    }
    return { lines, flat };
  }
}
