import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { makeFunctionReference } from "convex/server";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Settled, Writer } from "../../../docs/spec/queries/watches.yaml";

const bulk = makeFunctionReference<"mutation">("reads:bulk");
const bump = makeFunctionReference<"mutation">("reads:bump");
const listing = makeFunctionReference<"query">("reads:listed");

const TYPING_MS = 12_000;
const PACE = 16;
const OPENS = [
  [2_000, listing, "a"],
  [6_000, listing, "b"],
] as const;

/** The `opening` product check: {@link Settled}, {@link Writer}. */
export class OpeningCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "opening");
    const guard = setTimeout(
      () => verdict.fail("the opening check stalled past its guard"),
      guardMs,
    );
    const failures: string[] = [];
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    const device = new Replica(join(stores, `opening-${run}`, "store.db"), url);
    await device.open(true);
    await device.idle();
    for (const of of ["", "-a", "-b"])
      await device.mutation(bulk, { run: `${run}${of}`, from: 0, count: 8 });
    await device.idle();

    let typing = true;
    let keystrokes = 0;
    const typed = (async () => {
      const until = performance.now() + TYPING_MS;
      while (performance.now() < until) {
        const next = performance.now() + PACE;
        await device.mutation(bump, { run, n: 0, body: `typed ${keystrokes}` });
        keystrokes += 1;
        const wait = next - performance.now();
        if (wait > 0) await new Promise((resolve) => setTimeout(resolve, wait));
      }
      typing = false;
    })();

    const opened: { at: number; firstMs: number | null; whileTyping: boolean }[] = [];
    const stops: (() => void)[] = [];
    const opening = OPENS.map(async ([at, reference, of]) => {
      await new Promise((resolve) => setTimeout(resolve, at));
      const from = performance.now();
      const first = await new Promise<number | null>((resolve) => {
        const late = setTimeout(() => resolve(null), settleMs);
        const answered = () => {
          clearTimeout(late);
          resolve(performance.now() - from);
        };
        stops.push(device.watch(reference, { run: `${run}-${of}` }, answered, answered));
      });
      opened.push({ at, firstMs: first, whileTyping: first !== null && typing });
    });
    await Promise.all([typed, ...opening]);
    for (const stop of stops) stop();
    await device.idle();
    await device.destroy();
    clearTimeout(guard);

    for (const open of opened) {
      if (open.firstMs === null)
        failures.push(`the open at ${open.at} ms never answered within ${settleMs} ms`);
    }
    for (const failure of failures) console.error(`opening: ${failure}`);
    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "opening",
      phase: "once",
      ops: keystrokes,
      ms: performance.now() - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: "node",
      rows: [row],
      scale,
      keystrokes,
      opened,
      check: { pass: failures.length === 0, failures },
    };
    console.log(`opening: ${keystrokes} keystrokes; ${JSON.stringify(opened)}`);
    if (out !== undefined) {
      const written = `${out}.backend.${scale}.opening.json`;
      mkdirSync(dirname(written), { recursive: true });
      writeFileSync(written, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
