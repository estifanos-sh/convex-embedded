import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { GenericId } from "convex/values";

import { Lineage } from "../src/component/sequenced/lineage";
import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Collected } from "../../../docs/spec/mutations/delete.yaml";
import type { Order } from "../../../docs/spec/fields/detached.yaml";

const seed = makeFunctionReference<"mutation">("notes:seed");
const edit = makeFunctionReference<"mutation">("notes:edit");
const append = makeFunctionReference<"mutation">("notes:append");
const remove = makeFunctionReference<"mutation">("notes:remove");
const save = makeFunctionReference<"mutation">("history:save");
const restore = makeFunctionReference<"mutation">("history:restore");
const get = makeFunctionReference<"query">("history:get");
const revisions = makeFunctionReference<"query">("history:list");
const kept = makeFunctionReference<"query">("sequencer:kept");

/** Notes the check seeds: the first stays, the rest are deleted. */
const NOTES = 3;
/** The collaborative fields every note holds. */
const FIELDS = ["body", "plain", "doc"];

interface Shape {
  text: string;
  items: { n: number }[];
  plain: string;
}

/**
 * The `collect` product check: {@link Collected} and the {@link Order} laws for a deleted row's
 * fields, against the private backend `run.ts --venue backend` deployed the bench's application to.
 * One device (on the addon, in this process) holds `NOTES` hosted notes whole, so it pins every
 * field of each, and writes into each one's rich text, plain text and list; it saves a revision of
 * the first two.
 *
 * 1. `delete`: a hosted mutation deletes every note but the first. The device's pages stop
 *    listing them, so it releases its pins, and the deployment's pass collects their fields:
 *    every document each field held (head, log, copy, tree pages, placements, rendered rope) is
 *    gone, while the first note's fields are kept.
 * 2. `restore`: the second note's revision is still listed, and the device restores the first
 *    note's revision after a hosted write moved it on: the note is the saved one again, on the
 *    deployment and the device.
 *
 * Every wait is bounded by `EMBEDDED_CHECKS_SETTLE_MS` and the run by `EMBEDDED_BENCH_GUARD_MS`.
 * It writes `PREFIX.backend.SCALE.collect.json` and exits 1 when red.
 */
export class CollectCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    let stage = "start";
    const verdict = new Verdict(out, scale, "collect");
    const guard = setTimeout(
      () => verdict.fail(`the check stalled past its guard at ${stage}`),
      guardMs,
    );
    const hosted = new ConvexHttpClient(url);
    const failures: string[] = [];
    const started = performance.now();
    const wait = async (what: string, done: () => Promise<boolean>): Promise<boolean> => {
      const deadline = performance.now() + settleMs;
      while (performance.now() < deadline) {
        if (await done()) return true;
        await new Promise((resolve) => setTimeout(resolve, 200));
      }
      failures.push(`${stage}: ${what} within ${settleMs} ms`);
      return false;
    };
    const run = crypto.randomUUID().slice(0, 8);
    const device = new Replica(join(stores, `collect-${run}`, "store.db"), url);
    const idle = () =>
      Promise.race([
        device.idle().then(() => true),
        new Promise<boolean>((resolve) => setTimeout(() => resolve(false), settleMs)),
      ]);
    const held = async (id: GenericId<"notes">) =>
      (await hosted.query(kept, { field: Lineage.ref("notes", id, "body") })) as string[];

    stage = "seed";
    const ids = (await hosted.mutation(seed, { run, count: NOTES })) as GenericId<"notes">[];
    if (ids.length !== NOTES) throw new Error("collect: the seed made too few notes");
    await device.open(true);
    const stops: (() => void)[] = [];
    await Promise.all(
      ids.map(
        (id) =>
          new Promise<void>((resolve) => {
            stops.push(
              device.watch<Shape | null>(get, { id }, (answer) => {
                if (answer !== null) resolve();
              }),
            );
          }),
      ),
    );
    stage = "write";
    for (const [at, id] of ids.entries()) {
      await device.mutation(edit, { id, pos: 0, remove: 0, text: `rich ${at}` });
      await device.mutation(edit, { id, pos: 0, remove: 0, text: `plain ${at}`, plain: true });
      await device.mutation(append, { id, n: at });
    }
    const [first, second] = ids as [GenericId<"notes">, GenericId<"notes">];
    const saved = (await device.mutation(save, { id: first })) as Shape & { revId: string };
    const other = (await device.mutation(save, { id: second })) as Shape & { revId: string };
    const settled = await idle();
    if (!settled)
      failures.push(
        `write: the device never went idle${device.fault === undefined ? "" : `: ${device.fault}`}`,
      );
    await wait("the device's writes to land", async () => {
      const shown = (await hosted.query(get, { id: first })) as Shape | null;
      return shown?.text === saved.text && shown.plain === saved.plain;
    });
    await hosted.mutation(edit, { id: first, pos: 0, remove: 0, text: "moved " });

    stage = "delete";
    const deleted = ids.slice(1);
    for (const id of deleted) await hosted.mutation(remove, { id });
    const fields = deleted.flatMap((id) => FIELDS.map((field) => Lineage.ref("notes", id, field)));
    const left = async () => {
      const tables = await Promise.all(
        fields.map(async (field) => (await hosted.query(kept, { field })) as string[]),
      );
      return tables.flat();
    };
    if (
      !(await wait(
        "every field of the deleted notes to be collected",
        async () => (await left()).length === 0,
      ))
    )
      console.error(
        `collect: the deleted notes' fields still hold ${[...new Set(await left())].join(", ")}`,
      );
    if (!(await held(first)).includes("heads")) failures.push("delete: the kept note's field went");

    stage = "restore";
    const listed = (await hosted.query(revisions, { id: second })) as { revId: string }[];
    if (!listed.some(({ revId }) => revId === other.revId))
      failures.push("restore: the deleted note's revision is no longer listed");
    let restored: Shape | null = null;
    try {
      restored = (await device.mutation(restore, { id: first, revId: saved.revId })) as Shape;
    } catch (error) {
      failures.push(`restore: the restore failed: ${String(error).slice(0, 200)}`);
    }
    if (restored !== null && (restored.text !== saved.text || restored.plain !== saved.plain))
      failures.push("restore: the device's restore did not write the saved note back");
    const matches = await wait("the deployment and the device to hold the saved note", async () => {
      const shown = (await hosted.query(get, { id: first })) as Shape | null;
      const local = (await device.query(get, { id: first })) as Shape | null;
      return (
        shown?.text === saved.text &&
        shown.plain === saved.plain &&
        local?.text === shown.text &&
        local.plain === shown.plain &&
        JSON.stringify(local.items) === JSON.stringify(shown.items)
      );
    });
    if (!matches)
      console.error(
        `collect: saved ${JSON.stringify(saved)}, deployment ${JSON.stringify(await hosted.query(get, { id: first }))}, device ${JSON.stringify(await device.query(get, { id: first }))}`,
      );
    for (const stop of stops) stop();
    await device.destroy();
    const ended = performance.now();

    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "collect",
      phase: "once",
      ops: NOTES,
      ms: ended - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: "node",
      rows: [row],
      timed: [(performance.timeOrigin + started) / 1000, (performance.timeOrigin + ended) / 1000],
      check: {
        pass: failures.length === 0,
        failures,
        root: "not exposed by the product",
        lost: 0,
        intended: { heads: 0, rejected: 0 },
        happened: { heads: 0, rejected: 0 },
        cascade: { count: 0, records: 0, fraction: 0 },
        devices: [{ device: 0, idle: settled, valuesMatch: matches }],
      },
      collect: { deleted: deleted.length, fields: fields.length },
    };
    for (const failure of failures) console.error(`collect: ${failure}`);
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.collect.json`;
      await mkdir(dirname(path), { recursive: true });
      await writeFile(path, JSON.stringify(report, null, 2));
    }
    console.info(`check collect: ${JSON.stringify(report.check)}`);
    clearTimeout(guard);
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
