import { mkdirSync, writeFileSync } from "node:fs";
import { createConnection, createServer, type Server, type Socket } from "node:net";
import { dirname, join } from "node:path";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { BrowserReplica } from "./tabs/replica";
import { Verdict } from "./verdict";

/**
 * How the hop treats a dial while it is down: `refuse` resets the connection as it is accepted,
 * as a host with no route or no listener does; `drop` accepts it and resets it once the device
 * sent its WebSocket upgrade request, before the handshake's answer; `hang` takes the upgrade
 * request and never answers it, as a route that lost its packets does.
 */
type Fault = "refuse" | "drop" | "hang";

/**
 * The device's one TCP hop to the deployment, which fails every dial as its `fault` says until it
 * is raised, and counts the dials it saw.
 */
class Gate {
  dials = 0;
  private up = false;
  private server: Server | undefined;
  private readonly live = new Set<Socket>();
  private waiters: { count: number; resolve: () => void }[] = [];
  private failures = 0;

  constructor(
    private readonly target: URL,
    private readonly fault: Fault,
  ) {}

  async open(): Promise<string> {
    const server = createServer((inbound) => {
      this.dials += 1;
      inbound.on("error", () => undefined);
      if (!this.up) {
        if (this.fault === "refuse") this.fail(inbound);
        else if (this.fault === "drop") inbound.once("data", () => this.fail(inbound));
        else {
          this.live.add(inbound);
          inbound.once("data", () => this.failed(inbound));
        }
        return;
      }
      const outbound = createConnection(Number(this.target.port), this.target.hostname);
      outbound.on("error", () => undefined);
      for (const socket of [inbound, outbound]) {
        this.live.add(socket);
        socket.on("close", () => this.live.delete(socket));
      }
      inbound.pipe(outbound);
      outbound.pipe(inbound);
      inbound.on("close", () => outbound.destroy());
      outbound.on("close", () => inbound.destroy());
    });
    this.server = server;
    await new Promise<void>((listening) => server.listen(0, "127.0.0.1", listening));
    const address = server.address();
    if (typeof address !== "object" || address === null) throw new Error("the hop has no port");
    return `http://127.0.0.1:${address.port}`;
  }

  /** Resolves once the hop has failed `count` dials. */
  failing(count: number): Promise<void> {
    if (this.failures >= count) return Promise.resolve();
    return new Promise((resolve) => this.waiters.push({ count, resolve }));
  }

  raise(): void {
    this.up = true;
  }

  close(): void {
    for (const socket of this.live) socket.destroy();
    this.server?.close();
  }

  private fail(socket: Socket): void {
    socket.resetAndDestroy();
    this.failed(socket);
  }

  private failed(_socket: Socket): void {
    this.failures += 1;
    const due = this.waiters.filter((waiting) => waiting.count <= this.failures);
    this.waiters = this.waiters.filter((waiting) => waiting.count > this.failures);
    for (const waiting of due) waiting.resolve();
  }
}

/**
 * A trial: the hop fails the device's first dial as `fault` says, then is raised. `network` is
 * what the device's network hint says: `up` throughout, `bounce` down and up again once the dial
 * failed, as a browser's `offline` and `online` events do, or `boot` down from before the client
 * opens and up once the hop is raised, as a device that boots offline.
 */
interface Case {
  readonly name: string;
  readonly fault: Fault;
  readonly network: "up" | "bounce" | "boot";
  /** The dials the hop fails before it is raised. */
  readonly failures: number;
}

const CASES: readonly Case[] = [
  { name: "boot-offline", fault: "refuse", network: "up", failures: 1 },
  { name: "boot-offline-long", fault: "refuse", network: "up", failures: 4 },
  { name: "boot-offline-online", fault: "refuse", network: "bounce", failures: 1 },
  { name: "boot-hinted", fault: "refuse", network: "boot", failures: 0 },
  { name: "handshake-drop", fault: "drop", network: "up", failures: 1 },
  { name: "handshake-drop-online", fault: "drop", network: "bounce", failures: 1 },
  { name: "handshake-hang-online", fault: "hang", network: "bounce", failures: 1 },
];

interface Trial {
  readonly name: string;
  readonly synced: boolean;
  /** Dials the hop saw: the failed first, and those until the device synced. */
  readonly dials: number;
  /** From the hop's raise to the device's `online` and `idle`. */
  readonly ms: number;
  readonly fault?: string;
}

/**
 * The `handshake` product check, docs/laws/settlement.md ("Clocks"): a socket that fails before
 * it opens is a socket that failed, and the session reconnects after it as it does after a close
 * that follows an open, on Convex's backoff while the network is up and at once on `online`.
 *
 * Each case opens a fresh device, on the addon in this process or a browser (`--host browser`),
 * whose only route to the deployment is a hop that fails its first dial: refused at accept
 * (`boot-offline`; `boot-offline-online` with the network hint going down and up after it;
 * `boot-hinted` with the hint down from the open until the hop is raised), or reset after the
 * upgrade request (`handshake-drop`, and `handshake-drop-online` with the hint bouncing). The hop is then raised, and the device must
 * reach `online` and `idle` with no reload. Counted: the dials the hop saw and the milliseconds
 * from the raise to idle; waits are bounded by `EMBEDDED_CHECKS_SETTLE_MS` as a hang guard. It
 * writes `PREFIX.backend.SCALE.handshake.json` and exits 1 when red.
 */
export class HandshakeCheck {
  constructor(
    private readonly setting: Setting,
    private readonly browser: { name: string; built: string } | undefined,
  ) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    const host = this.browser?.name ?? "node";
    const verdict = new Verdict(out, scale, "handshake", this.browser?.name);
    let stage = "open";
    const guard = setTimeout(
      () => verdict.fail(`the handshake check stalled past its guard at ${stage}`),
      guardMs,
    );
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    const failures: string[] = [];
    const trials: Trial[] = [];
    for (const trial of CASES) {
      stage = trial.name;
      const gate = new Gate(new URL(url), trial.fault);
      const via = await gate.open();
      const at = join(stores, `handshake-${run}-${trial.name}`);
      const browsing =
        this.browser === undefined
          ? undefined
          : new BrowserReplica(this.browser.name, at, this.browser.built, via, 1);
      const device = browsing ?? new Replica(join(at, "store.db"), via);
      const failed = gate.failing(trial.failures);
      const hint = async (online: boolean) => {
        if (browsing !== undefined) await browsing.hint(online);
        else if (device instanceof Replica) await device.online(online);
      };
      if (trial.network === "boot") {
        if (browsing !== undefined) await browsing.open(true, true);
        else {
          await device.open(true);
          await hint(false);
        }
      } else {
        await device.open(true);
        await failed;
      }
      gate.raise();
      const raised = performance.now();
      if (trial.network === "bounce") await hint(false);
      if (trial.network !== "up") await hint(true);
      let timer: ReturnType<typeof setTimeout> | undefined;
      const synced = await Promise.race([
        device.idle().then(() => true),
        new Promise<boolean>((resolve) => {
          timer = setTimeout(() => resolve(false), settleMs);
        }),
      ]);
      clearTimeout(timer);
      const ms = performance.now() - raised;
      const fault = device.fault;
      trials.push({
        name: trial.name,
        synced,
        dials: gate.dials,
        ms,
        ...(fault === undefined ? {} : { fault }),
      });
      if (!synced)
        failures.push(
          `${trial.name}: the device never synced within ${settleMs} ms after the hop was raised, ${gate.dials} dials${fault === undefined ? "" : ` (${fault})`}`,
        );
      console.log(
        `handshake ${host} ${trial.name}: ${synced ? "synced" : "never synced"}, ${gate.dials} dials, ${ms.toFixed(0)} ms from the raise`,
      );
      await device.destroy();
      gate.close();
    }

    clearTimeout(guard);
    for (const failure of failures) console.error(`handshake: ${failure}`);
    const row: Row = {
      browser: host,
      scale,
      subject: "embedded",
      workload: "handshake",
      phase: "once",
      ops: CASES.length,
      ms: performance.now() - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: host,
      rows: [row],
      scale,
      trials,
      check: { pass: failures.length === 0, failures },
    };
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.handshake.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
