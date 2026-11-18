import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { makeFunctionReference } from "convex/server";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { record } from "../src/lib/record";
import type { Device } from "../../../docs/spec/fields/base.yaml";
import type { Taken } from "../../../docs/spec/queries/watches.yaml";

const create = makeFunctionReference<"mutation">("notes:create");
const write = makeFunctionReference<"mutation">("notes:write");
const whole = makeFunctionReference<"query">("notes:whole");

const text = (row: unknown): string | undefined => {
  const body = record(record(row)?.body)?.text;
  return typeof body === "string" ? body : undefined;
};

/**
 * The `taken` product check: {@link Taken}, the interleaving `typists-10` lost a keystroke to
 * (device 4's row #111 of `wfoldcost/b2`), driven through the page's and the store thread's
 * messages rather than their timing. One offline Node device shows a note's rich text and types
 * as a typist does, each keystroke the text it shows with one more character, written whole
 * ({@link Device}). It writes `a`; the main thread blocks until the store thread posted that
 * write's answer, so the page has not read it, and then writes `ab`, posted behind it. The page's
 * next answer, which the store thread posted before it read `ab`, is the first a keystroke reads:
 * it writes that answer's text with `c`. The note must end `abc`, and every answer the page is
 * handed after it wrote `ab` must hold `b`; a page handed `a` there writes `ac`, and its base,
 * which holds every row of its writer, deletes `b`.
 *
 * The block is the one wait on another thread, ended by the store thread's post; the check's
 * guard bounds it. It writes `PREFIX.backend.SCALE.taken.json` and exits 1 when red.
 */
export class TakenCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, guardMs } = this.setting;
    let stage = "open";
    const guard = setTimeout(() => {
      console.error(`taken: stalled past its guard at ${stage}: ${JSON.stringify(failures)}`);
      process.exit(1);
    }, guardMs);
    const failures: string[] = [];
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    const watched = new Int32Array(new SharedArrayBuffer(4));
    const device = new Replica(join(stores, `taken-${run}`, "store.db"), url, {
      watched: watched.buffer,
    });
    await device.open(false);
    stage = "create";
    const id = await device.mutation(create, {});
    if (typeof id !== "string") throw new Error(`notes:create answered ${String(id)}`);
    const shown: string[] = [];
    let after: number | undefined;
    let keystroke: Promise<unknown> | undefined;
    let read: string | undefined;
    const stop = device.watch<unknown>(whole, { id }, (row) => {
      const body = text(row);
      if (body === undefined) return;
      shown.push(body);
      if (after === undefined || keystroke !== undefined) return;
      read = body;
      keystroke = device.mutation(write, { id, body: { text: `${body}c`, marks: [] } });
    });
    await device.until<unknown>(whole, { id }, (row) => text(row) === "");
    stage = "a";
    const seen = Atomics.load(watched, 0);
    const first = device.mutation(write, { id, body: { text: "a", marks: [] } });
    const waited = Atomics.wait(watched, 0, seen, guardMs);
    if (waited === "timed-out") failures.push("the store thread posted no answer for `a`");
    stage = "ab";
    after = shown.length;
    const second = device.mutation(write, { id, body: { text: "ab", marks: [] } });
    await Promise.all([first, second]);
    stage = "abc";
    const landed = await device.until<unknown>(whole, { id }, (row) =>
      (text(row) ?? "").includes("c"),
    );
    await keystroke;
    const final = await device.until<unknown>(whole, { id }, () => true);
    stop();
    const handed = shown.slice(after);
    const stale = handed.filter((body) => !body.includes("b"));
    if (read !== "ab")
      failures.push(
        `the first answer handed after \`ab\` was written showed ${JSON.stringify(read)}`,
      );
    if (stale.length > 0)
      failures.push(
        `${stale.length} of the ${handed.length} answers handed after \`ab\` was written lack \`b\`: ${JSON.stringify(stale)}`,
      );
    if (text(final) !== "abc")
      failures.push(
        `the note ends ${JSON.stringify(text(final))}, not "abc" (it showed ${JSON.stringify(text(landed))} once \`c\` landed)`,
      );
    clearTimeout(guard);
    await device.close();
    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "taken",
      phase: "once",
      ops: 3,
      ms: performance.now() - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: "node",
      rows: [row],
      scale,
      counts: { handed: handed.length, stale: stale.length, shown },
      check: { pass: failures.length === 0, failures },
    };
    console.log(`taken: ${JSON.stringify(report.counts)} ${JSON.stringify(report.check)}`);
    if (out !== undefined) {
      const at = `${out}.backend.${scale}.taken.json`;
      mkdirSync(dirname(at), { recursive: true });
      writeFileSync(at, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
