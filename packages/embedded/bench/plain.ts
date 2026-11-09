import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Diff } from "../../../docs/spec/fields/kinds.yaml";
import type { Archive as ArchiveLaw } from "../../../docs/spec/mutations/revisions.yaml";
import type { Staged } from "../../../docs/spec/storage/ids.md";
import type { Rendered } from "../../../docs/spec/fields/lineage.yaml";

const create = makeFunctionReference<"mutation">("structured:create");
const rename = makeFunctionReference<"mutation">("structured:rename");
const retitle = makeFunctionReference<"mutation">("structured:retitle");
const add = makeFunctionReference<"mutation">("structured:add");
const place = makeFunctionReference<"mutation">("structured:place");
const block = makeFunctionReference<"query">("structured:block");
const snapshot = makeFunctionReference<"query">("structured:snapshot");
const whole = makeFunctionReference<"query">("structured:held");

type Sheet = { name: string; title: string; blocks: (string | null)[] } | null;

/**
 * The `plain` product check: a plain write reaches every device, whatever that device wrote to
 * the row before ({@link Diff}: a write to a collaborative field authors
 * that field alone). Two devices on the addon in this process hold one sheet, a plain `name`
 * beside a collaborative `title`; the editor writes only the title, then the name is renamed:
 *
 * 1. `after`: the editor types into the title; once the deployment holds it, the renamer renames.
 * 2. `hosted`: the editor types again; once it lands, the deployment renames through the same
 *    mutation, run by no device.
 * 3. `offline`: the editor types offline, comes back, and once it lands the renamer renames.
 *    Offline it also inserts a block and reads it back in the same mutation and in a later
 *    query: a row its own device minted resolves at once ({@link Staged}).
 * 4. `concurrent`: the editor types and the renamer renames at once.
 * 5. `insert`: the editor inserts a block and writes its id into the sheet's body; the run
 *    compiles the same bytes, so the record merges and its device archives no revision
 *    ({@link Rendered}; {@link ArchiveLaw}).
 *
 * Each stage ends when the deployment and both devices show the same name and title; a device
 * that keeps its own copy of the plain name fails the stage. Every wait is bounded by
 * `EMBEDDED_CHECKS_SETTLE_MS` and the run by `EMBEDDED_BENCH_GUARD_MS`. It writes
 * `PREFIX.backend.SCALE.plain.json` and exits 1 when red.
 */
export class PlainCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    let stage = "seed";
    const verdict = new Verdict(out, scale, "plain");
    const guard = setTimeout(
      () => verdict.fail(`the check stalled past its guard at ${stage}`),
      guardMs,
    );
    const hosted = new ConvexHttpClient(url);
    const failures: string[] = [];
    const stages: Record<string, { ms: number; adopted: boolean }> = {};
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    await hosted.mutation(create, { run, name: "n0" });
    const editorPath = join(stores, `plain-${run}-editor`, "store.db");
    let editor = new Replica(editorPath, url);
    const renamer = new Replica(join(stores, `plain-${run}-renamer`, "store.db"), url);
    await editor.open(true);
    await renamer.open(true);
    const held = (device: Replica) => {
      const stops = [
        device.watch(whole, { run }, () => {}),
        device.watch(snapshot, { run }, () => {}),
      ];
      return () => {
        for (const stop of stops) stop();
      };
    };
    let stopEditor = held(editor);
    held(renamer);

    const bounded = <T>(waited: Promise<T>): Promise<T | undefined> =>
      Promise.race([
        waited,
        new Promise<undefined>((resolve) => setTimeout(() => resolve(undefined), settleMs)),
      ]);
    const shown = (sheet: Sheet) => (sheet === null ? "none" : `${sheet.name} "${sheet.title}"`);
    /** Waits until the deployment and both devices show `name` and one title; answers the title. */
    const lands = async (name: string, title?: string): Promise<boolean> => {
      const begun = performance.now();
      const deadline = begun + settleMs;
      let there: Sheet = null;
      while (performance.now() < deadline) {
        there = (await hosted.query(snapshot, { run })) as Sheet;
        if (there !== null && there.name === name && (title === undefined || there.title === title))
          break;
        await new Promise((resolve) => setTimeout(resolve, 100));
      }
      if (there === null || there.name !== name) {
        failures.push(`${stage}: the deployment shows ${shown(there)}, not ${name}`);
        stages[stage] = { ms: performance.now() - begun, adopted: false };
        return false;
      }
      // A title write in flight when the name landed moves the deployment's title after this read:
      // the devices are held to the title the deployment shows once they settle, read again.
      let want = there.title;
      let missed: [string, Sheet][] = [];
      for (;;) {
        missed = [];
        for (const [label, device] of [
          ["editor", editor],
          ["renamer", renamer],
        ] as const) {
          const title = want;
          const seen = await bounded(
            device.until<Sheet>(
              snapshot,
              { run },
              (sheet) => sheet !== null && sheet.name === name && sheet.title === title,
            ),
          );
          if (seen === undefined)
            missed.push([label, (await device.query(snapshot, { run })) as Sheet]);
        }
        there = (await hosted.query(snapshot, { run })) as Sheet;
        if (there === null || there.title === want) break;
        want = there.title;
      }
      const adopted = missed.length === 0;
      for (const [label, last] of missed)
        failures.push(
          `${stage}: the ${label} shows ${shown(last)} where the deployment shows ${shown(there)}`,
        );
      stages[stage] = { ms: performance.now() - begun, adopted };
      return adopted;
    };
    await lands("n0");

    stage = "after";
    await editor.mutation(retitle, { run, at: 0, text: "ab" });
    await lands("n0", "ab");
    await renamer.mutation(rename, { run, name: "n1" });
    await lands("n1");

    stage = "hosted";
    await editor.mutation(retitle, { run, at: 2, text: "cd" });
    await lands("n1", "abcd");
    await hosted.mutation(rename, { run, name: "n2" });
    await lands("n2");

    stage = "offline";
    await editor.close();
    editor = new Replica(editorPath, url);
    await editor.open(false);
    await editor.mutation(retitle, { run, at: 0, text: "ef" });
    try {
      const answered = await editor.mutation(place, { run, content: "kl" });
      const placed = typeof answered === "string" ? answered : "";
      if ((await editor.query(block, { id: placed })) === null)
        failures.push(
          `offline: a later query reads the block ${placed} the device inserted as null`,
        );
    } catch (error) {
      failures.push(`offline: an insert read back in its own mutation threw: ${String(error)}`);
    }
    await editor.close();
    editor = new Replica(editorPath, url);
    await editor.open(true);
    stopEditor = held(editor);
    await lands("n2", "efabcd");
    await renamer.mutation(rename, { run, name: "n3" });
    await lands("n3");

    stage = "concurrent";
    await Promise.all([
      editor.mutation(retitle, { run, at: 1, text: "gh" }),
      renamer.mutation(rename, { run, name: "n4" }),
    ]);
    await lands("n4");

    stage = "insert";
    const retained = editor.retained.length;
    await editor.mutation(add, { run, at: 0, content: "ij" });
    await lands("n4");
    await bounded(editor.until<Sheet>(snapshot, { run }, (sheet) => sheet?.blocks[0] === "ij"));
    await editor.idle();
    const archived = editor.retained.slice(retained);
    if (archived.length > 0)
      failures.push(
        `insert: an applied insert archived ${archived.length} revisions (${JSON.stringify(archived)})`,
      );
    stages[stage] = { ms: 0, adopted: archived.length === 0 };

    stopEditor();
    await editor.destroy();
    await renamer.destroy();
    const ended = performance.now();
    clearTimeout(guard);
    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "plain",
      phase: "once",
      ops: Object.keys(stages).length,
      ms: ended - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: "node",
      rows: [row],
      timed: [(performance.timeOrigin + started) / 1000, (performance.timeOrigin + ended) / 1000],
      stages,
      check: {
        pass: failures.length === 0,
        failures,
        root: "not exposed by the product",
        lost: 0,
        intended: { heads: 0, rejected: 0 },
        happened: { heads: 0, rejected: 0 },
        cascade: { count: 0, records: 0, fraction: 0 },
        devices: [
          { device: 0, idle: true, valuesMatch: failures.length === 0 },
          { device: 1, idle: true, valuesMatch: failures.length === 0 },
        ],
      },
    };
    for (const failure of failures) console.error(`plain: ${failure}`);
    if (out !== undefined) {
      const reportPath = `${out}.backend.${scale}.plain.json`;
      await mkdir(dirname(reportPath), { recursive: true });
      await writeFile(reportPath, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
