import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { EmbeddedError } from "../src/lib/error";
import { record, text } from "../src/lib/record";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Terminal } from "../../../docs/spec/sync/replication.yaml";

const seed = makeFunctionReference<"mutation">("refused:seed");
const rows = makeFunctionReference<"query">("refused:rows");

const REPLICATION = "EMBEDDED_REPLICATION";

/**
 * The connections the device may make, armed, before the check stops waiting for replication to
 * end: a driver that reconnects for an answer reaches it, one that ends never connects.
 */
const LOOP = 8;

type Json = Record<string, unknown>;
type Row = { n: number; body: string };

/**
 * The `terminal` product check: {@link Terminal}, Principles 3, 5 and 8 on one device. No
 * deployment answers a push with more answers than its batch carried, so the bench's tamper
 * (`linear/tamper.ts`, `answers`) doubles each push answer's first, which the driver refuses as a
 * protocol error: an answer the next connection would meet again.
 *
 * 1. `seed`: the device writes a row online and goes idle, on one connection.
 * 2. `armed`: the device writes a second row, whose push the deployment applies and whose answer
 *    the device refuses: replication reads `error` `EMBEDDED_REPLICATION` once, the watch of the
 *    row's query answers that error, and the device connects no more.
 * 3. `local`: a third write commits on the device, counted in flight with the second, and still no
 *    connection goes out.
 * 4. `fixed`: disarmed, the network drops and returns, the event that meets the deployment anew:
 *    one connection, every write lands once and the watch answers the rows.
 */
export class TerminalCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, stores, out, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "terminal");
    let phase = "seed";
    let connects = 0;
    let looped = (): void => {};
    const guard = setTimeout(
      () =>
        verdict.fail(
          `the terminal check stalled past its guard at ${phase}: ${connects} connections, ${surfaced} errors surfaced, ${JSON.stringify(device.state())}`,
        ),
      guardMs,
    );
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const device = new Replica(join(stores, `terminal-${run}.db`), url, {
      taps: {
        sent: (sent) => {
          const frame = JSON.parse(sent) as Json;
          if (frame.type !== "Connect") return;
          connects += 1;
          if (connects >= LOOP) looped();
        },
      },
    });
    await device.open(true);
    const watched = { run: `${run}:a` };
    await device.mutation(seed, { run: `${run}:seed`, count: 1 });
    await device.idle();
    const seeded = connects;

    phase = "armed";
    let surfaced = 0;
    let erred = false;
    let observing = true;
    const statuses: string[] = [];
    void device.reach((state) => {
      const replication = record(state.replication);
      const code = text(record(replication?.error)?.code);
      const status = text(replication?.status) ?? "unknown";
      if (statuses.at(-1) !== status) statuses.push(status);
      const now = status === "error" && code === REPLICATION;
      if (now && !erred) surfaced += 1;
      erred = now;
      return !observing;
    });
    const errors: (string | undefined)[] = [];
    await device.tamper("answers");
    const stop = device.watch<Row[]>(
      rows,
      watched,
      () => {},
      (error) => errors.push(error instanceof EmbeddedError ? error.code : String(error)),
    );
    await device.mutation(seed, { run: `${run}:a`, count: 1 });
    const ended = await Promise.race([
      device
        .replication((state) => state.status === "error" && replicationCode(state) === REPLICATION)
        .then(() => true),
      new Promise<boolean>((resolve) => (looped = () => resolve(false))),
    ]);
    const armed = connects - seeded;

    phase = "local";
    await device.mutation(seed, { run: `${run}:b`, count: 1 });
    const inflightLocal = inflight(device.state());
    const local = connects - seeded;
    const errorsWhileEnded = errors.length;
    const surfacedWhileEnded = surfaced;

    phase = "fixed";
    const before = connects;
    const tampered = await device.tamper(null);
    await device.online(false);
    await device.online(true);
    const fixed = await device.until<Row[]>(rows, watched, (answer) => answer.length === 1);
    await device.idle();
    const reconnected = connects - before;
    const landed = {
      a: ((await hosted.query(rows, { run: `${run}:a` })) as Row[]).length,
      b: ((await hosted.query(rows, { run: `${run}:b` })) as Row[]).length,
    };
    observing = false;
    stop();
    await device.close();
    await device.destroy();
    clearTimeout(guard);

    const failures = [
      ...(seeded === 1 ? [] : [`the seed took ${seeded} connections, not 1`]),
      ...(ended ? [] : [`armed, the device connected ${armed} times and replication never ended`]),
      ...(armed === 0 ? [] : [`armed, the device connected ${armed} more times, not 0`]),
      ...(surfacedWhileEnded === 1
        ? []
        : [`the failure surfaced ${surfacedWhileEnded} times, not once`]),
      ...(errorsWhileEnded === 1 && errors[0] === REPLICATION
        ? []
        : [`the watch answered ${JSON.stringify(errors)} while ended, not ${REPLICATION} once`]),
      ...(inflightLocal >= 2 ? [] : [`the kept writes counted ${inflightLocal} in flight, not 2`]),
      ...(local === 0 ? [] : [`the local write took ${local} connections`]),
      ...(reconnected === 1 ? [] : [`the network's return took ${reconnected} connections, not 1`]),
      ...(landed.a === 1 && landed.b === 1
        ? []
        : [`the deployment holds ${landed.a} and ${landed.b} rows of the kept writes, not 1 each`]),
      ...(fixed.length === 1 ? [] : [`the watch answered ${fixed.length} rows, not 1`]),
    ];
    const report = {
      browser: "node",
      rows: [],
      scale,
      tampered,
      seeded,
      ended,
      armed,
      surfaced: surfacedWhileEnded,
      statuses,
      errors,
      inflightLocal,
      reconnected,
      landed,
      check: { pass: failures.length === 0, failures },
    };
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.terminal.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, JSON.stringify(report, null, 2));
    }
    console.log(`check terminal: ${JSON.stringify(report)}`);
    if (failures.length > 0) {
      console.error(`check terminal: ${failures.join("; ")}`);
      process.exitCode = 1;
    }
  }
}

function replicationCode(state: unknown): string | undefined {
  return text(record(record(state)?.error)?.code);
}

function inflight(state: unknown): number {
  const count = record(record(state)?.session)?.inflightMutations;
  return typeof count === "number" ? count : 0;
}
