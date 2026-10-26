import { mkdir, writeFile } from "node:fs/promises";
import { dirname } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Versions } from "./versions";

const seed = makeFunctionReference<"mutation">("titles:seed");
const ids = makeFunctionReference<"query">("titles:ids");
const edit = makeFunctionReference<"mutation">("titles:edit");

/**
 * The `search-hosted` scale gate (docs/laws/search.md, Hosted versions): one title typed `scale`
 * keystrokes by hosted writes of `titles:edit`, each a placement at its head that writes the
 * title's version and settles the one before. Typed a word on and off again, the text stays one
 * size, so what grows with `scale` is history alone. At rest the title holds one version, equal
 * to the text, and one mark: marks are bounded by versions in flight, never by history. The
 * documents each placement writes are read from the function log by table (`run.ts`).
 */
export class SearchHostedCheck {
  constructor(private readonly setting: { url: string; scale: number; out: string | undefined }) {}

  async run(): Promise<void> {
    const { url, scale, out } = this.setting;
    const hosted = new ConvexHttpClient(url);
    const run = `h${crypto.randomUUID().slice(0, 8)}`;
    await hosted.mutation(seed, { run, n: 0, title: "alpha beta" });
    const [row] = (await hosted.query(ids, { run })) as { id: string; title: string }[];
    if (row === undefined) throw new Error("the seeded title is not there");
    const started = performance.now();
    for (let at = 0; at < scale; at += 1) {
      const typed = at % 2 === 0;
      await hosted.mutation(edit, {
        id: row.id,
        pos: 10,
        remove: typed ? 0 : 5,
        text: typed ? " word" : "",
      });
    }
    const typed = performance.now();
    const [now] = (await hosted.query(ids, { run })) as { id: string; title: string }[];
    const rest = await new Versions(hosted).rest(
      new Map([[row.id, now?.title ?? ""]]),
      [row.id],
      performance.now() + 60_000,
    );
    const rested = performance.now();
    const failures = [
      ...(rest.wrong === 0 ? [] : [`the title holds no exact version: ${rest.sample}`]),
      ...(rest.marks <= rest.live ? [] : [`${rest.marks} marks held at rest for ${rest.live} row`]),
      ...(rest.duties === 0 ? [] : [`${rest.duties} settlements owed at rest`]),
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
      check: { pass: failures.length === 0, failures, keystrokes: scale, versions: rest },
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
