import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { makeFunctionReference } from "convex/server";
import { ConvexError } from "convex/values";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";

const echo = makeFunctionReference<"action">("actions:echo");
const refuse = makeFunctionReference<"action">("actions:refuse");
const linger = makeFunctionReference<"action">("actions:linger");
const create = makeFunctionReference<"mutation">("notes:create");

/** How long the lingering action runs on the deployment: the check cuts its socket long before. */
const LINGER_MS = 20_000;

/**
 * The `actions` product check: the deployment's own actions a device calls, which its core sends
 * on the replication session as Convex's client does (`crates/device/src/hosted.rs`), against the
 * private backend `run.ts --venue backend` deployed the bench's application to.
 *
 * 1. `answered`: an action answers its value, and one handed a local id the device just inserted
 *    is sent once the insert maps it, carrying the hosted id the deployment validates.
 * 2. `convexError`: an action that throws a `ConvexError` rejects with it, its `data` intact and
 *    its message the one convex-js gives (`[CONVEX A(path)] …`).
 * 3. `offline`: with no deployment configured, and with one the device cannot reach, an action is
 *    refused `EMBEDDED_OFFLINE` at once, never queued.
 * 4. `lost`: the device's socket is cut while an action is in flight; it fails with Convex's
 *    "Connection lost while action was in flight", and is never sent again once the device
 *    reconnects.
 *
 * Every wait is bounded by `EMBEDDED_CHECKS_SETTLE_MS` and the run by `EMBEDDED_BENCH_GUARD_MS`. It
 * writes `PREFIX.backend.SCALE.actions.json` and exits 1 when red.
 */
export class ActionsCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    let stage = "start";
    const verdict = new Verdict(out, scale, "actions");
    const guard = setTimeout(
      () => verdict.fail(`the check stalled past its guard at ${stage}`),
      guardMs,
    );
    const failures: string[] = [];
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    const bounded = <T>(what: string, work: Promise<T>): Promise<T | undefined> =>
      Promise.race([
        work,
        new Promise<undefined>((resolve) =>
          setTimeout(() => {
            failures.push(`${what} did not end within ${settleMs} ms`);
            resolve(undefined);
          }, settleMs),
        ),
      ]);
    const failure = async (what: string, work: Promise<unknown>): Promise<unknown> => {
      try {
        const value = await bounded(what, work);
        failures.push(`${what} answered ${JSON.stringify(value)}`);
        return undefined;
      } catch (error) {
        return error;
      }
    };
    const code = (error: unknown): unknown =>
      error !== null && typeof error === "object" ? Reflect.get(error, "code") : undefined;

    stage = "answered";
    let actionFrames = 0;
    let onAction: (() => void) | undefined;
    const device = new Replica(join(stores, `actions-${run}`, "store.db"), url, {
      taps: {
        sent: (text) => {
          if (!text.includes('"type":"Action"')) return;
          actionFrames += 1;
          onAction?.();
        },
      },
    });
    await device.open(true);
    const echoed = await bounded("an action", device.deployed(echo, { text: run }));
    if (JSON.stringify(echoed) !== JSON.stringify({ text: run }))
      failures.push(`an action answered ${JSON.stringify(echoed)}`);
    const note = (await device.mutation(create, {})) as string;
    const named = (await bounded(
      "an action naming a local id",
      device.deployed(echo, { text: run, note }),
    )) as { note?: string } | undefined;
    if (named?.note === undefined || named.note === note || named.note.includes("|"))
      failures.push(`an action handed ${note} carried ${JSON.stringify(named)}`);

    stage = "convexError";
    const thrown = await failure("a refusing action", device.deployed(refuse, { code: run }));
    if (
      !(thrown instanceof ConvexError) ||
      JSON.stringify(thrown.data) !== JSON.stringify({ code: run })
    )
      failures.push(`a refusing action threw ${String(thrown)}`);
    else if (!thrown.message.startsWith("[CONVEX A(actions:refuse)]"))
      failures.push(`a refusing action's message is ${thrown.message}`);

    stage = "lost";
    const sent = actionFrames;
    const cut = new Promise<void>((resolve) => {
      onAction = () => {
        onAction = undefined;
        device.network.cut();
        resolve();
      };
    });
    const lingering = failure(
      "an action whose socket was cut",
      device.deployed(linger, { ms: LINGER_MS }),
    );
    await bounded("the lingering action to be sent", cut);
    const lost = await lingering;
    if (
      !(lost instanceof Error) ||
      !lost.message.includes("Connection lost while action was in flight")
    )
      failures.push(`an action whose socket was cut threw ${String(lost)}`);
    device.network.raise();
    await bounded("the device to reconnect", device.idle());
    await bounded("a later action", device.deployed(echo, { text: run }));
    if (actionFrames !== sent + 2)
      failures.push(`the device sent ${actionFrames - sent} action frames for two actions`);

    stage = "offline";
    await device.close();
    await device.open(false);
    const undeployed = await failure(
      "an action with no deployment",
      device.deployed(echo, { text: run }),
    );
    if (code(undeployed) !== "EMBEDDED_OFFLINE")
      failures.push(`an action with no deployment threw ${String(undeployed)}`);
    await device.destroy();
    const away = new Replica(join(stores, `actions-${run}-away`, "store.db"), url, { down: true });
    await away.open(true);
    const unreachable = await failure("an action offline", away.deployed(echo, { text: run }));
    if (code(unreachable) !== "EMBEDDED_OFFLINE")
      failures.push(`an action offline threw ${String(unreachable)}`);
    await away.destroy();
    const ended = performance.now();

    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "actions",
      phase: "once",
      ops: 7,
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
        devices: [{ device: 0, idle: true, valuesMatch: true }],
      },
    };
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.actions.json`;
      await mkdir(dirname(path), { recursive: true });
      await writeFile(path, JSON.stringify(report, null, 2));
    }
    console.info(`check actions: ${JSON.stringify(report.check)}`);
    clearTimeout(guard);
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
