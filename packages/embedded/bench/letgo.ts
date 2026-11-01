import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Lineage } from "../src/component/sequenced/lineage";
import { BasezeroCheck } from "./basezero";
import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import type { Follow } from "../../../docs/spec/fields/disclosure.yaml";

const seed = makeFunctionReference<"mutation">("cards:seed");
const stats = makeFunctionReference<"query">("sequencer:stats");
const one = makeFunctionReference<"query">("cards:one");

/** How the device came back to settle its insert. */
type Case = "session" | "reopen" | "rotated";

/**
 * The `letgo` product check: {@link Follow} for a field of a row the device inserted offline. A
 * Node device cuts its network, inserts a card with a note, and comes back, in the same session
 * (`session`), after closing and reopening its store (`reopen`), or as a copy of itself restored
 * after a twin spent its counter, so its replica rotates and it holds the field before the insert
 * settles under the fresh replica (`rotated`): the insert settles to a hosted id, the note's record
 * merges, and no page discloses the field, so the device lets it go and the deployment holds no
 * pin of it. It writes `PREFIX.backend.SCALE.letgo.json` and exits 1 when red.
 */
export class LetgoCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    let stage = "open";
    const failures: string[] = [];
    const guard = setTimeout(() => {
      console.error(`letgo: stalled past its guard at ${stage}: ${JSON.stringify(failures)}`);
      process.exit(1);
    }, guardMs);
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const pins: Record<Case, unknown> = {
      session: undefined,
      reopen: undefined,
      rotated: undefined,
    };
    const first = 2 ** 42 + Number.parseInt(run, 16) * 2;
    for (const [index, held] of (["session", "reopen", "rotated"] as const).entries()) {
      stage = held;
      const n = first + index * 8;
      const path = join(stores, `letgo-${run}`, `${held}.db`);
      const device = new Replica(path, url);
      await device.open(true);
      await device.idle();
      if (held === "rotated") {
        stage = "rotated: twin";
        const copied = join(stores, `letgo-${run}`, "copy", "rotated.db");
        await device.close();
        await BasezeroCheck.files(path, copied);
        await device.open(true);
        await device.mutation(seed, { n: n + 1 });
        await device.idle();
        await device.close();
        await BasezeroCheck.files(copied, path);
        stage = "rotated: restored";
        await device.open(false);
        await device.mutation(seed, { n: n + 2 });
        await device.mutation(seed, { n: n + 3 });
      } else {
        device.network.cut();
        await device.replication(({ status }) => status !== "online");
      }
      const lineage = String(await device.mutation(seed, { n, note: "hello" }));
      stage = `${held}: settle`;
      if (held !== "session") {
        await device.close();
        await device.open(true);
      } else device.network.raise();
      let timer: ReturnType<typeof setTimeout> | undefined;
      const idle = await Promise.race([
        device.idle().then(() => true),
        new Promise<false>((resolve) => {
          timer = setTimeout(() => resolve(false), settleMs);
        }),
      ]);
      clearTimeout(timer);
      if (!idle)
        failures.push(
          `${held}: not idle within ${settleMs} ms: ${device.fault ?? JSON.stringify(device.state())}`,
        );
      if ((await hosted.query(one, { n })) === null)
        failures.push(`${held}: the deployment holds no card of the insert`);
      const field = Lineage.ref("cards", lineage, "note");
      const read = async () =>
        ((await hosted.query(stats, { field })) as { pin: number | null } | null)?.pin;
      const deadline = performance.now() + settleMs;
      let pin = await read();
      while (pin !== null && performance.now() < deadline) {
        await new Promise((resolve) => setTimeout(resolve, 200));
        pin = await read();
      }
      pins[held] = pin;
      if (pin !== null)
        failures.push(`${held}: the deployment holds pin ${String(pin)} of the let-go field`);
      await device.destroy();
    }
    clearTimeout(guard);
    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "letgo",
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
      counts: { pins },
      check: { pass: failures.length === 0, failures },
    };
    if (out !== undefined) {
      const at = `${out}.backend.${scale}.letgo.json`;
      mkdirSync(dirname(at), { recursive: true });
      writeFileSync(at, JSON.stringify(report, null, 2));
    }
    console.log(JSON.stringify(report.counts), JSON.stringify(failures));
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
