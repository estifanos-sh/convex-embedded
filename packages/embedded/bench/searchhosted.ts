import { mkdir, writeFile } from "node:fs/promises";
import { dirname } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { ResetCheck } from "./reset";
import type { Rendered } from "../../../docs/spec/fields/log.yaml";

const seed = makeFunctionReference<"mutation">("titles:seed");
const ids = makeFunctionReference<"query">("titles:ids");
const edit = makeFunctionReference<"mutation">("titles:edit");
const search = makeFunctionReference<"query">("titles:search");
const create = makeFunctionReference<"mutation">("notes:create");
const set = makeFunctionReference<"mutation">("notes:set");
const type = makeFunctionReference<"mutation">("notes:edit");
const move = makeFunctionReference<"mutation">("titles:move");
const seedMany = makeFunctionReference<"mutation">("titles:seedMany");
const cut = makeFunctionReference<"mutation">("titles:cut");

/** Rounds of the forced race, each four writes of the title at once. */
const RACE = 50;

/** Titles each moved and, at once, typed into and deleted in one transaction. */
const CUTS = 50;

/**
 * The `search-hosted` scale gate ({@link Rendered}): one title typed `scale` keystrokes by hosted
 * writes of `titles:edit`, each rendering the title's row. Typed a word on and off again, the text
 * stays one size, so what grows with `scale` is history alone; the documents each write touches are
 * read from the function log (`run.ts`). Each keystroke is followed by the same keystroke into a
 * note's plain text, a collaborative text no search index names (`notes:edit`). Once typed, a search
 * finds the title (`titles:search`, documents read at `scale` edits of its row); then `scale` more
 * titles are seeded one a mutation and searched (documents read at `scale` rows). Each round then
 * moves the title out of its filter and back and types into it, four mutations sent at once; last,
 * `CUTS` titles are each moved and, at once, typed into and deleted in one transaction. None fails.
 */
export class SearchHostedCheck {
  constructor(private readonly setting: { url: string; scale: number; out: string | undefined }) {}

  async run(): Promise<void> {
    const { url, scale, out } = this.setting;
    await ResetCheck.fresh();
    const hosted = new ConvexHttpClient(url);
    const run = `h${crypto.randomUUID().slice(0, 8)}`;
    await hosted.mutation(seed, { run, n: 0, title: "alpha beta" });
    const [row] = (await hosted.query(ids, { run })) as { id: string; title: string }[];
    if (row === undefined) throw new Error("the seeded title is not there");
    const note = (await hosted.mutation(create, {})) as string;
    await hosted.mutation(set, { id: note, plain: "alpha beta" });
    const started = performance.now();
    for (let at = 0; at < scale; at += 1) {
      const typed = at % 2 === 0;
      const change = { pos: 10, remove: typed ? 0 : 5, text: typed ? " word" : "" };
      await hosted.mutation(edit, { id: row.id, ...change });
      await hosted.mutation(type, { id: note, ...change, plain: true });
    }
    const typed = performance.now();
    const raced: string[] = [];
    const skip = { skipQueue: true };
    for (let round = 0; round < RACE; round += 1)
      await Promise.all(
        [
          hosted.mutation(move, { id: row.id, run: `${run}~` }, skip),
          hosted.mutation(edit, { id: row.id, pos: 10, remove: 0, text: " race" }, skip),
          hosted.mutation(move, { id: row.id, run }, skip),
          hosted.mutation(edit, { id: row.id, pos: 10, remove: 5, text: "" }, skip),
        ].map((sent) => sent.catch((error: unknown) => raced.push(String(error).slice(0, 200)))),
      );
    await hosted.mutation(move, { id: row.id, run });
    const cuts = `${run}c`;
    await hosted.mutation(seedMany, { run: cuts, n: CUTS, title: "alpha beta" });
    const cutIds = ((await hosted.query(ids, { run: cuts })) as { id: string }[]).map(
      ({ id }) => id,
    );
    let moved = 0;
    for (const id of cutIds)
      await Promise.all([
        hosted.mutation(move, { id, run: `${cuts}~` }, skip).then(
          () => (moved += 1),
          () => undefined,
        ),
        hosted
          .mutation(cut, { id, pos: 5, text: " cut" }, skip)
          .catch((error: unknown) => raced.push(String(error).slice(0, 200))),
      ]);
    const edited = (await hosted.query(search, { run, query: "alpha" })) as unknown[];
    const many = `${run}g`;
    for (let n = 0; n < scale; n += 1)
      await hosted.mutation(seed, { run: many, n, title: `gamma ${n}` });
    const rows = (await hosted.query(search, { run: many, query: "gamma" })) as unknown[];
    const rested = performance.now();
    const failures = [
      ...(edited.length === 1 ? [] : [`the typed title's search answered ${edited.length} rows`]),
      ...(raced.length === 0 ? [] : [`${raced.length} raced writes failed: ${raced[0]}`]),
      ...(rows.length === 25 ? [] : [`the seeded titles' search answered ${rows.length} rows`]),
    ];
    const measured: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "search-hosted",
      phase: "once",
      ops: scale,
      ms: typed - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: "node",
      rows: [measured],
      timed: [(performance.timeOrigin + started) / 1000, (performance.timeOrigin + rested) / 1000],
      check: {
        pass: failures.length === 0,
        failures,
        keystrokes: scale,
        raced: RACE * 4,
        cut: { titles: cutIds.length, moved },
      },
    };
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.search-hosted.json`;
      await mkdir(dirname(path), { recursive: true });
      await writeFile(path, JSON.stringify(report, null, 2));
    }
    console.info(`check search-hosted: ${JSON.stringify(report.check)}`);
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
