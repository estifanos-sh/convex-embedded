import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Replica } from "./linear/replica";
import type { Venue } from "./search";
import { Verdict, type Row } from "./verdict";
import type { Transition } from "../../../docs/spec/queries/watches.yaml";
import type { First } from "../../../docs/spec/storage/ids.md";

const create = makeFunctionReference<"mutation">("structured:create");
const add = makeFunctionReference<"mutation">("structured:add");
const outline = makeFunctionReference<"query">("structured:outline");
const page = makeFunctionReference<"query">("structured:page");
const whole = makeFunctionReference<"query">("structured:held");

/** The blocks the device adds in each round: online, each settling before the next, and offline. */
const BLOCKS = 8;

/** What one update showed: the ids the outline lists and those the page of blocks holds. */
type Shown = { outline: string[]; page: string[] };

function decodeShown([listed, paged]: unknown[]): Shown | undefined {
  if (!Array.isArray(listed) || paged === undefined || paged === null) return undefined;
  const rows: unknown = Object(paged).page;
  if (!Array.isArray(rows)) return undefined;
  return {
    outline: listed.map(String),
    page: rows.map((row: unknown) => String(Object(row)._id)),
  };
}

/**
 * The `refile` product check: {@link Transition} over {@link First}. One Node device watches a
 * sheet's outline (its body's block ids) and a page of its blocks, two queries reading the same
 * rows, as the notes demo's editor does. It adds blocks online, each settling before the next,
 * then offline, and comes back: each add files a block under its minted id and lists it in the
 * body, and its settlement files the pair and nothing else, so the device names each block by the
 * id it minted for the store's life. Every update either watch is handed reads both, so it shows
 * one transition whole; one where the outline and the page list different ids (`split`) is red,
 * and so is one that no longer shows an id an earlier update showed (`changed`): no block is
 * deleted, so such an id was renamed.
 *
 * Each wait is bounded by `EMBEDDED_CHECKS_SETTLE_MS` as a hang guard. It writes
 * `PREFIX.backend.SCALE.refile.json` and exits 1 when red.
 */
export class RefileCheck {
  constructor(private readonly setting: Venue) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "refile");
    let stage = "open";
    const guard = setTimeout(
      () => verdict.fail(`the refile check stalled past its guard at ${stage}`),
      guardMs,
    );
    const failures: string[] = [];
    const run = crypto.randomUUID().slice(0, 8);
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

    await new ConvexHttpClient(url).mutation(create, { run, name: run });
    const device = new Replica(join(stores, `refile-${run}`, "store.db"), url);
    await device.open(true);
    await device.hold(whole, { run }, (held) => held !== null);
    const counts = { updates: 0, shown: 0, split: 0, changed: 0 };
    const examples: Shown[] = [];
    const seen = new Set<string>();
    const renamed: { gone: string[]; shown: Shown }[] = [];
    const stop = device.together(
      [
        { reference: outline, args: { run } },
        { reference: page, args: { run, paginationOpts: { numItems: 4 * BLOCKS, cursor: null } } },
      ],
      (answers) => {
        counts.updates += 1;
        const shown = decodeShown(answers);
        if (shown === undefined) return;
        counts.shown += 1;
        const listed = new Set(shown.outline);
        const paged = new Set(shown.page);
        const gone = [...seen].filter((id) => !listed.has(id) && !paged.has(id));
        if (gone.length > 0) {
          counts.changed += 1;
          if (renamed.length < 4) renamed.push({ gone, shown });
        }
        for (const id of [...listed, ...paged]) seen.add(id);
        const outside = [
          ...shown.outline.filter((id) => !paged.has(id)),
          ...shown.page.filter((id) => !listed.has(id)),
        ];
        if (outside.length === 0) return;
        counts.split += 1;
        if (examples.length < 4) examples.push(shown);
      },
    );
    const listed = (count: number) =>
      device.until<string[]>(outline, { run }, (ids) => ids.length === count);
    await bounded(listed(0), "the empty outline");

    stage = "online";
    for (let index = 0; index < BLOCKS; index++) {
      await device.mutation(add, { run, at: index, content: `online ${index}` });
      await bounded(device.idle(), `online add ${index} settled`);
    }
    await bounded(listed(BLOCKS), "the online blocks listed");

    stage = "offline";
    device.network.cut();
    await bounded(
      device.replication(({ status }) => status !== "online"),
      "the network down",
    );
    for (let index = 0; index < BLOCKS; index++)
      await device.mutation(add, { run, at: 0, content: `offline ${index}` });
    device.network.raise();
    await bounded(device.idle(), "the offline adds settled");
    await bounded(listed(2 * BLOCKS), "the offline blocks listed");
    stop();
    await device.close();
    clearTimeout(guard);

    if (counts.split > 0)
      failures.push(
        `${counts.split} of ${counts.shown} updates showed the outline and the page listing different blocks: ${JSON.stringify(examples)}`,
      );
    if (counts.changed > 0)
      failures.push(
        `${counts.changed} of ${counts.shown} updates no longer showed an id an earlier one showed, so a block's id changed: ${JSON.stringify(renamed)}`,
      );
    for (const failure of failures) console.error(`refile: ${failure}`);
    console.log(`refile: ${JSON.stringify(counts)}`);
    const row: Row = {
      browser: "node",
      scale,
      workload: "refile",
      ops: 2 * BLOCKS,
    };
    const report = {
      browser: "node",
      rows: [row],
      scale,
      counts,
      examples,
      renamed,
      check: { pass: failures.length === 0, failures },
    };
    if (out !== undefined) {
      const at = `${out}.backend.${scale}.refile.json`;
      mkdirSync(dirname(at), { recursive: true });
      writeFileSync(at, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
