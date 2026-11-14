import { mkdirSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import { PushWire } from "./callsize";
import type { Setting } from "./search";

const seed = makeFunctionReference<"mutation">("notes:seed");
const write = makeFunctionReference<"mutation">("notes:write");
const whole = makeFunctionReference<"query">("notes:whole");
const text = makeFunctionReference<"query">("notes:text");

/** The offline nest writes each size types, as k4fix's harness did. */
const SIZES = [100, 1000];
const MARKS = 0xf0000;

const bytesUnder = (path: string): number =>
  readdirSync(path, { withFileTypes: true }).reduce(
    (sum, entry) =>
      sum +
      (entry.isDirectory()
        ? bytesUnder(join(path, entry.name))
        : statSync(join(path, entry.name)).size),
    0,
  );

/**
 * The offline nest gate (`docs/spec` writers build, §7): a device offline types `n` writes, each
 * one nested after the last (the next scalar typed at the end of what it just wrote), then drains
 * them. Counted for each `n`: the store's bytes the writes added before the device was online
 * (its unsent records and its own state, not told apart), the bytes of the push calls it sent,
 * and their records. A regression guard against a key minted at authoring, whose bytes grow with
 * the nest's depth: it cannot be red on main, whose records carry no keys.
 */
export class NestCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, guardMs } = this.setting;
    let stage = "open";
    const guard = setTimeout(() => {
      console.error(`nest: stalled past its guard at ${stage}`);
      process.exit(1);
    }, guardMs);
    const failures: string[] = [];
    const started = performance.now();
    const hosted = new ConvexHttpClient(url);
    const sizes: Record<string, number>[] = [];
    for (const keys of SIZES) {
      const run = crypto.randomUUID().slice(0, 8);
      const wire = new PushWire();
      const path = join(stores, `nest-${run}`);
      const device = new Replica(join(path, "store.db"), url, {
        taps: { sent: (frame) => wire.sent(frame), received: (frame) => wire.received(frame) },
      });
      await device.open(true);
      stage = `seed ${keys}`;
      const [id] = (await hosted.mutation(seed, { run, count: 1 })) as string[];
      device.watch(whole, { id }, () => {});
      await device.until(whole, { id }, (row) => row !== null);
      await device.idle();
      stage = `offline ${keys}`;
      await device.online(false);
      const before = bytesUnder(path);
      let typed = "";
      for (let at = 0; at < keys; at += 1) {
        typed += String.fromCodePoint(MARKS + at);
        await device.mutation(write, { id, body: { text: typed, marks: [] } });
      }
      const held = bytesUnder(path) - before;
      stage = `drain ${keys}`;
      wire.calls.length = 0;
      const begun = performance.now();
      await device.online(true);
      await device.idle();
      const drained = performance.now() - begun;
      const calls = wire.calls.filter((call) => call.records > 0);
      const there = String(await hosted.query(text, { id }));
      if (Array.from(there).length !== keys)
        failures.push(`${keys} nest writes: the deployment holds ${Array.from(there).length}`);
      sizes.push({
        keys,
        heldBytes: held,
        heldBytesPerWrite: Math.round((100 * held) / keys) / 100,
        sentBytes: calls.reduce((sum, call) => sum + call.bytes, 0),
        sentBytesPerWrite:
          Math.round((100 * calls.reduce((sum, call) => sum + call.bytes, 0)) / keys) / 100,
        calls: calls.length,
        records: calls.reduce((sum, call) => sum + call.records, 0),
        drainMs: Math.round(drained),
      });
      await device.destroy();
    }
    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "nest",
      phase: "once",
      ops: SIZES.reduce((sum, keys) => sum + keys, 0),
      ms: performance.now() - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    if (out !== undefined) {
      const report = `${out}.backend.${scale}.nest.json`;
      mkdirSync(dirname(report), { recursive: true });
      writeFileSync(
        report,
        JSON.stringify(
          {
            rows: [row],
            timed: [started / 1000, performance.now() / 1000],
            nest: sizes,
            check: { pass: failures.length === 0, failures },
          },
          null,
          2,
        ),
      );
    }
    console.info(`check nest: ${JSON.stringify(sizes)}`);
    clearTimeout(guard);
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
