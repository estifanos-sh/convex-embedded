import { execFile } from "node:child_process";
import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { promisify } from "node:util";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { GenericId, Value } from "convex/values";

import { Lineage } from "../src/component/sequenced/lineage";
import { Values } from "../src/sequence/values";
import { Large } from "./linear/large";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict, type Row } from "./verdict";
import type { Elsewhere, Raw } from "../../../docs/spec/sync/drift.yaml";
import type { Parted } from "../../../docs/spec/fields/log.yaml";

const seed = makeFunctionReference<"mutation">("notes:seed");
const edit = makeFunctionReference<"mutation">("notes:edit");
const get = makeFunctionReference<"query">("history:get");
const whole = makeFunctionReference<"query">("notes:whole");
const archive = makeFunctionReference<"query">("notes:archive");
const kept = makeFunctionReference<"query">("sequencer:kept");
const kick = makeFunctionReference<"mutation">("fieldlog:kick");
const adoption = makeFunctionReference<"mutation">("notes:adoption");
const adoptions = makeFunctionReference<"query">("notes:adopted");
const adopt = makeFunctionReference<"mutation">("notes:adopt");

const FIELDS = ["body", "plain", "doc"];

interface Shape {
  text: string;
}

interface Ran {
  ok: boolean;
  out: string;
}

interface Counted {
  idle: boolean;
  collected: boolean;
  archived: string[];
  shown: unknown;
  sent: number;
  ms: number;
}

/**
 * The `raw` product check ({@link Raw}, {@link Elsewhere}, {@link Parted}), as `SPEC.md` states
 * it: writes run with the Convex CLI, as an operator runs them.
 */
export class RawCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    let stage = "start";
    const verdict = new Verdict(out, scale, "raw");
    const guard = setTimeout(
      () => verdict.fail(`the check stalled past its guard at ${stage}`),
      guardMs,
    );
    const hosted = new ConvexHttpClient(url);
    const failures: string[] = [];
    const started = performance.now();
    const within = async (done: () => Promise<boolean>): Promise<boolean> => {
      const deadline = performance.now() + settleMs;
      while (performance.now() < deadline) {
        if (await done()) return true;
        await new Promise((resolve) => setTimeout(resolve, 200));
      }
      return false;
    };
    const settles = (device: Replica) =>
      Promise.race([
        device.idle().then(() => true),
        new Promise<boolean>((resolve) => setTimeout(() => resolve(false), settleMs)),
      ]);
    const left = async (fields: readonly string[]) =>
      (
        await Promise.all(
          fields.map(async (field) => (await hosted.query(kept, { field })) as string[]),
        )
      ).flat().length;

    stage = "patch";
    const run = crypto.randomUUID().slice(0, 8);
    const [id] = (await hosted.mutation(seed, { run, count: 1 })) as [GenericId<"notes">];
    await hosted.mutation(edit, { id, pos: 0, remove: 0, text: "kept" });
    const patched = await RawCheck.convex([
      "run",
      "raw:patch",
      JSON.stringify({ id, run, body: "raw" }),
    ]);
    if (!patched.ok) failures.push(`patch: the rich text column was refused: ${patched.out}`);
    await hosted.mutation(kick, {
      table: "notes",
      rowId: id,
      field: "body",
      ref: Lineage.ref("notes", id, "body"),
    });
    const text = ((await hosted.query(get, { id })) as Shape | null)?.text;
    if (text !== "raw") failures.push(`patch: the note reads ${JSON.stringify(text)}`);
    await hosted.mutation(edit, { id, pos: 3, remove: 0, text: " after" });
    const adopted = ((await hosted.query(get, { id })) as Shape | null)?.text;
    if (adopted !== "raw after")
      failures.push(`patch: the next replicated write read ${JSON.stringify(adopted)}`);
    const plain = await RawCheck.convex([
      "run",
      "raw:patch",
      JSON.stringify({ id, run: `${run}-plain` }),
    ]);
    if (!plain.ok) failures.push(`patch: the plain column was refused: ${plain.out}`);

    stage = "import";
    const imports = join(stores, `raw-${run}`);
    await mkdir(imports, { recursive: true });
    const imported = async (name: string, row: Record<string, unknown>): Promise<Ran> => {
      const file = join(imports, `${name}.jsonl`);
      await writeFile(file, `${JSON.stringify(row)}\n`);
      return await RawCheck.convex(["import", "--table", "notes", "--append", "-y", file]);
    };
    const count = async (named: string) =>
      Number((await RawCheck.convex(["run", "raw:count", JSON.stringify({ run: named })])).out);
    const valued = await imported("valued", {
      run: `${run}-valued`,
      body: { text: "imported", marks: [] },
    });
    if (!valued.ok) failures.push(`import: a note holding a rich text was refused: ${valued.out}`);
    if ((await count(`${run}-valued`)) !== 1) failures.push("import: the note was not stored");
    const bare = await imported("bare", { run: `${run}-bare` });
    if (!bare.ok) failures.push(`import: a note of plain fields was refused: ${bare.out}`);
    if ((await count(`${run}-bare`)) !== 1) failures.push("import: the plain note was not stored");

    stage = "large";
    const larges: Record<string, { adopted: boolean; edited: boolean }> = {};
    const lineup = new Replica(join(stores, `raw-large-${run}`, "store.db"), url);
    await lineup.open(true);
    for (const large of Large.all) {
      stage = `large ${large.shape}`;
      const id = (await hosted.mutation(adoption, {
        run: `${run}-${large.shape}`,
      })) as GenericId<"adoptions">;
      const wrote = await RawCheck.convex([
        "run",
        "raw:large",
        JSON.stringify({ id, shape: large.shape }),
      ]);
      if (!wrote.ok) failures.push(`${large.shape}: the plain write was refused: ${wrote.out}`);
      await hosted.mutation(kick, {
        table: "adoptions",
        rowId: id,
        field: large.column,
        ref: Lineage.ref("adoptions", id, large.column),
      });
      const column = async (): Promise<Value | undefined> => {
        const row: unknown = await hosted.query(adoptions, { id });
        return typeof row === "object" && row !== null ? Reflect.get(row, large.column) : undefined;
      };
      const read = await column();
      const adoptedBack = read !== undefined && Values.equal(read, large.value);
      if (!adoptedBack) failures.push(`${large.shape}: the row read back apart from its write`);
      await lineup.hold(adoptions, { id }, (row) => row !== null);
      await lineup.mutation(adopt, { id, shape: large.shape });
      if (!(await settles(lineup))) failures.push(`${large.shape}: the device never went idle`);
      const expected = large.edited;
      const edited = await within(async () => {
        const now = await column();
        return now !== undefined && Values.equal(now, expected);
      });
      if (!edited) failures.push(`${large.shape}: the device's next edit never folded`);
      larges[large.shape] = { adopted: adoptedBack, edited };
    }
    await lineup.destroy();

    const cases: Record<string, Counted> = {};
    for (const name of ["unfollowed", "followed"] as const) {
      stage = name;
      const at = crypto.randomUUID().slice(0, 8);
      let back = false;
      let sent = 0;
      const taps = {
        sent: () => {
          if (back) sent += 1;
        },
      };
      const device = new Replica(join(stores, `raw-${at}`, "store.db"), url, { taps });
      const [note] = (await hosted.mutation(seed, { run: at, count: 1 })) as [GenericId<"notes">];
      const fields = FIELDS.map((field) => Lineage.ref("notes", note, field));
      await device.open(true);
      await device.hold(whole, { id: note }, (row) => row !== null);
      let stop = () => {};
      await new Promise<void>((resolve) => {
        stop = device.watch<Shape | null>(get, { id: note }, (answer) => {
          if (answer !== null) resolve();
        });
      });
      if (name === "followed") {
        await device.mutation(edit, { id: note, pos: 0, remove: 0, text: "online " });
        await device.idle();
      }
      await device.online(false);
      const typed = device.mutation(edit, {
        id: note,
        pos: 0,
        remove: 0,
        text: "raw ",
      }) as Promise<{ after: string }>;
      const shown = (await typed).after;
      const removed = await RawCheck.convex(["run", "raw:remove", JSON.stringify({ id: note })]);
      if (!removed.ok) failures.push(`${name}: the delete failed: ${removed.out}`);
      if (name === "followed" && (await left(fields)) === 0)
        failures.push(`${name}: the fields were collected before the device came back`);
      const from = performance.now();
      back = true;
      await device.online(true);
      const idle = await settles(device);
      const ms = performance.now() - from;
      if (!idle)
        failures.push(
          `${name}: the device never went idle${device.fault === undefined ? "" : `: ${device.fault}`}`,
        );
      const collected = await within(async () => (await left(fields)) === 0);
      if (!collected) failures.push(`${name}: the note's fields were never collected`);
      stop();
      await device.close();
      await device.open(false);
      const archived = (await device.query(archive, { id: note })) as string[];
      if (shown !== undefined && !archived.includes(shown))
        failures.push(
          `${name}: the offline write ${JSON.stringify(shown)} is not archived rejected (${JSON.stringify(archived)})`,
        );
      const local = await device.query(get, { id: note });
      if (local !== null) failures.push(`${name}: the device still shows the deleted note`);
      cases[name] = { idle, collected, archived, shown: local, sent, ms };
      await device.destroy();
    }
    const ended = performance.now();

    const row: Row = {
      browser: "node",
      scale,
      workload: "raw",
      ops: Object.keys(cases).length,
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
        intended: { heads: 0, rejected: Object.keys(cases).length - 1 },
        happened: {
          heads: 0,
          rejected: Object.values(cases).filter(({ archived }) => archived.length > 0).length,
        },
        cascade: { count: 0, records: 0, fraction: 0 },
        devices: Object.values(cases).map(({ idle, shown }, device) => ({
          device,
          idle,
          valuesMatch: shown === null,
        })),
      },
      answered: { patch: patched.out, import: valued.out },
      raw: cases,
      large: larges,
    };
    for (const failure of failures) console.error(`raw: ${failure}`);
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.raw.json`;
      await mkdir(dirname(path), { recursive: true });
      await writeFile(path, JSON.stringify(report, null, 2));
    }
    console.info(`check raw: ${JSON.stringify(report.check)} ${JSON.stringify(cases)}`);
    clearTimeout(guard);
    process.exit(failures.length === 0 ? 0 : 1);
  }

  /** One `convex` command against the bench's deployment, as an operator runs it. */
  static async convex(this: void, args: readonly string[]): Promise<Ran> {
    const { EMBEDDED_BENCH_PROJECT: project, EMBEDDED_BENCH_CONVEX: convex } = process.env;
    if (project === undefined || convex === undefined)
      throw new Error("the raw check needs EMBEDDED_BENCH_PROJECT and EMBEDDED_BENCH_CONVEX");
    try {
      const { stdout } = await promisify(execFile)(convex, [...args], {
        cwd: project,
        env: process.env,
      });
      return { ok: true, out: stdout.trim() };
    } catch (error) {
      const printed = ["stderr", "stdout"].map((stream) => {
        const held: unknown =
          typeof error === "object" && error !== null ? Reflect.get(error, stream) : undefined;
        return typeof held === "string" ? held : "";
      });
      return { ok: false, out: printed.join("").trim() };
    }
  }
}
