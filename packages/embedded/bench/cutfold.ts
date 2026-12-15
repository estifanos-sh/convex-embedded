import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { type Rich, stamp } from "../../../demos/notes/lib/rich";
import { Replica } from "./linear/replica";
import type { Venue } from "./search";
import { Verdict } from "./verdict";
import type { Cut } from "../../../docs/spec/fields/merge.yaml";
import type { Reseeded } from "../../../docs/spec/fields/log.yaml";

const create = makeFunctionReference<"mutation">("papers:create");
const insert = makeFunctionReference<"mutation">("papers:insert");
const type = makeFunctionReference<"mutation">("papers:type");
const split = makeFunctionReference<"mutation">("papers:split");
const get = makeFunctionReference<"query">("papers:get");
const outline = makeFunctionReference<"query">("papers:outline");
const page = makeFunctionReference<"query">("papers:page");

type Block = { _id: string; content: Rich; stamp?: number; seen?: { stamp?: number } };
type Page = { page: Block[]; isDone: boolean };

const ROUNDS = 6;
const TYPED = "this is not actually syncing";

/** Whether a block shows its text apart from the `stamp` the write of it set ({@link Cut}). */
const apart = (block: Block): boolean =>
  block.stamp !== undefined &&
  (block.seen?.stamp !== block.stamp || stamp(block.content) !== block.stamp);

/**
 * The `cutfold` product check: {@link Cut} over {@link Reseeded}. Each round one device holding a
 * paper and its outline types a block, splits it twice, inserts a fourth block and types
 * {@link TYPED} into it a keystroke at a time, each awaited, so the head of the fourth block's
 * content lands while a keystroke is minted into a call and not yet sent: no answer of its page
 * shows a block whose text is apart from the stamps the write of it set, no keystroke archives a
 * revision, and the block ends on the text typed.
 */
export class CutfoldCheck {
  constructor(private readonly setting: Venue) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "cutfold");
    let stage = "open";
    const guard = setTimeout(
      () => verdict.fail(`the cutfold check stalled past its guard at ${stage}`),
      guardMs,
    );
    const hosted = new ConvexHttpClient(url);
    type Round = { round: number; torn: number; retained: number; first?: string; last?: string };
    const rounds: Round[] = [];
    const paged = { numItems: 100, cursor: null };
    for (let round = 0; round < ROUNDS; round++) {
      stage = `round ${round}`;
      const run = crypto.randomUUID().slice(0, 8);
      const device = new Replica(join(stores, `cutfold-${run}`, "a.db"), url);
      await device.open(true);
      await device.idle();
      const paper = String(await hosted.mutation(create, { run }));
      device.watch(get, { paper }, () => {});
      await device.until(get, { paper }, (held) => held !== null);
      device.watch(outline, { paper }, () => {});
      const shown: Round = { round, torn: 0, retained: 0 };
      device.watch(page, { paper, paginationOpts: paged }, (answer: Page) => {
        for (const block of answer.page.filter(apart)) {
          shown.torn += 1;
          shown.first ??= `${JSON.stringify(block.content.text)} under stamp ${block.stamp}, content ${stamp(block.content)}`;
        }
      });
      const typing = async (id: string, typed: string): Promise<string> => {
        let text = "";
        for (const scalar of typed) {
          const base = text;
          text += scalar;
          await device.mutation(type, { id, text, base });
        }
        return text;
      };
      const first = String(await device.mutation(insert, { paper, after: null, text: "" }));
      const head = await typing(first, "This is someone typing");
      const second = String(
        await device.mutation(split, { id: first, at: head.length, base: head }),
      );
      await typing(second, "I am king");
      const third = String(await device.mutation(split, { id: second, at: 9, base: "I am king" }));
      const fourth = String(await device.mutation(insert, { paper, after: third, text: "" }));
      await typing(fourth, TYPED);
      await device.idle();
      const held = (await device.query(page, { paper, paginationOpts: paged })) as Page;
      const last = held.page.find((block) => block._id === fourth)?.content.text;
      if (last !== undefined) shown.last = last;
      shown.retained = device.retained.length;
      await device.destroy();
      rounds.push(shown);
    }
    clearTimeout(guard);
    const failures = rounds
      .filter(({ torn, retained, last }) => torn > 0 || retained > 0 || last !== TYPED)
      .map(
        ({ round, torn, retained, first, last }) =>
          `round ${round}: ${torn} torn answers (first ${first}), ${retained} revisions archived, the block ends ${JSON.stringify(last)}`,
      );
    const report = { scale, rounds, check: { pass: failures.length === 0, failures } };
    console.info(`check cutfold: ${JSON.stringify(report)}`);
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.cutfold.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
