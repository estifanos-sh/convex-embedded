import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { makeFunctionReference } from "convex/server";

import { Replica } from "./linear/replica";
import type { Venue } from "./search";
import { Verdict } from "./verdict";
import type { Taken } from "../../../docs/spec/queries/watches.yaml";
import type { Answered } from "../../../docs/spec/mutations/settlement.yaml";

const create = makeFunctionReference<"mutation">("papers:create");
const insert = makeFunctionReference<"mutation">("papers:insert");
const type = makeFunctionReference<"mutation">("papers:type");
const split = makeFunctionReference<"mutation">("papers:split");
const outline = makeFunctionReference<"query">("papers:outline");
const page = makeFunctionReference<"query">("papers:page");

const LETTERS = "abcdefghijklmnopqrstuvwxy";
/** The keystroke after which the burst splits the block at its end. */
const SPLIT = 9;

type Shown = { ids: string[]; text: string | undefined };

/**
 * The `readlag` product check: {@link Taken} and {@link Answered} under a keystroke burst. One
 * device watches a paper's outline and first page, as an editor does, with no optimistic update,
 * and types 25 keystrokes into one block with no await between them, splitting it at its end after
 * the 9th, online and then offline. Every update the two watches are handed after a call was made
 * shows that call's write (`made`), and so after it resolved (`resolved`): a block text shorter
 * than the last keystroke made, or an outline of one block once the split was made, is red.
 */
export class ReadlagCheck {
  constructor(private readonly setting: Venue) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "readlag");
    let stage = "open";
    const guard = setTimeout(
      () => verdict.fail(`the readlag check stalled past its guard at ${stage}`),
      guardMs,
    );
    const failures: string[] = [];
    const bounded = async <T>(waited: Promise<T>, what: string): Promise<T | undefined> => {
      let timer: ReturnType<typeof setTimeout> | undefined;
      const answer = await Promise.race([
        waited,
        new Promise<undefined>((resolve) => {
          timer = setTimeout(() => {
            failures.push(`${what}: did not settle within ${settleMs} ms`);
            resolve(undefined);
          }, settleMs);
        }),
      ]);
      clearTimeout(timer);
      return answer;
    };
    const run = crypto.randomUUID().slice(0, 8);
    const device = new Replica(join(stores, `readlag-${run}`, "store.db"), url);
    await device.open(true);
    const reports: Record<string, unknown>[] = [];

    for (const phase of ["online", "offline"] as const) {
      stage = phase;
      if (phase === "offline") {
        device.network.cut();
        await bounded(
          device.replication(({ status }) => status !== "online"),
          "the network down",
        );
      }
      const paper = String(await device.mutation(create, { run: `${run}-${phase}` }));
      const block = String(await device.mutation(insert, { paper, after: null, text: "" }));
      if (phase === "online") await bounded(device.idle(), "the paper settled");
      let made = { text: 0, split: false };
      let resolved = { text: 0, split: false };
      const counts = { updates: 0, made: 0, resolved: 0 };
      const examples: { shown: Shown; made: typeof made; resolved: typeof resolved }[] = [];
      let last: Shown | undefined;
      const stop = device.together(
        [
          { reference: outline, args: { paper } },
          { reference: page, args: { paper, paginationOpts: { numItems: 16, cursor: null } } },
        ],
        ([listed, paged]) => {
          if (!Array.isArray(listed) || paged === undefined || paged === null) return;
          const rows: unknown = Object(paged).page;
          if (!Array.isArray(rows)) return;
          const row: unknown = rows.find((each: unknown) => String(Object(each)._id) === block);
          const text: unknown = row === undefined ? undefined : Object(row).text;
          const shown = {
            ids: listed.map(String),
            text: typeof text === "string" ? text : undefined,
          };
          last = shown;
          counts.updates += 1;
          const behind = (floor: typeof made) =>
            (shown.text?.length ?? 0) < floor.text || (floor.split && shown.ids.length < 2);
          const late = behind(resolved);
          if (behind(made)) counts.made += 1;
          if (late) counts.resolved += 1;
          if ((late || behind(made)) && examples.length < 6)
            examples.push({ shown, made: { ...made }, resolved: { ...resolved } });
        },
      );
      await bounded(
        device.until<string[]>(outline, { paper }, (ids) => ids.length === 1),
        `${phase}: the outline`,
      );
      const calls: Promise<unknown>[] = [];
      for (let index = 1; index <= LETTERS.length; index++) {
        const text = LETTERS.slice(0, index);
        made = { ...made, text: index };
        calls.push(
          device.mutation(type, { id: block, text, base: LETTERS.slice(0, index - 1) }).then(() => {
            if (resolved.text < index) resolved = { ...resolved, text: index };
          }),
        );
        if (index === SPLIT) {
          made = { ...made, split: true };
          calls.push(
            device.mutation(split, { id: block, at: index, base: text }).then(() => {
              resolved = { ...resolved, split: true };
            }),
          );
        }
      }
      await bounded(Promise.all(calls), `${phase}: the burst resolved`);
      await bounded(
        device.until<string[]>(outline, { paper }, (ids) => ids.length === 2),
        `${phase}: the split listed`,
      );
      stop();
      const report = { phase, counts, last, examples };
      reports.push(report);
      if (counts.made > 0 || counts.resolved > 0)
        failures.push(
          `${phase}: ${counts.made} of ${counts.updates} updates missed a write already made, ${counts.resolved} one already resolved: ${JSON.stringify(examples)}`,
        );
    }
    device.network.raise();
    await bounded(device.idle(), "the burst settled");
    await device.close();
    clearTimeout(guard);

    for (const failure of failures) console.error(`readlag: ${failure}`);
    const report = {
      browser: "node",
      scale,
      phases: reports,
      check: { pass: failures.length === 0, failures },
    };
    console.log(`check readlag: ${JSON.stringify(report)}`);
    if (out !== undefined) {
      const at = `${out}.backend.${scale}.readlag.json`;
      mkdirSync(dirname(at), { recursive: true });
      writeFileSync(at, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
