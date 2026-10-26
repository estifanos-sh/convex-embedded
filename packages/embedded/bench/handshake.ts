import { mkdirSync, writeFileSync } from "node:fs";
import { createConnection, createServer, type Server, type Socket } from "node:net";

import type { ConnectionState } from "convex/browser";
import { dirname, join } from "node:path";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { BrowserReplica, type Observed } from "./tabs/replica";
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

  /** The hop goes down: every connection it carries ends, and later dials fail by its fault. */
  lower(): void {
    this.up = false;
    for (const socket of this.live) socket.destroy();
    this.live.clear();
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

/**
 * A browser trial of a page that loads with the network down, its hint down and the hop failing
 * each dial by `fault`: `reload` replicated once, then lost the network and loaded again; `boot`
 * loaded with it down on a fresh profile and again. Then the network returns, the hop raised and
 * the hint up, and nothing else happens on the page: it stays visible and focused.
 */
interface Reloaded {
  readonly mode: "reload" | "boot";
  readonly fault: Fault;
}
const RELOADED: readonly Reloaded[] = [
  { mode: "reload", fault: "refuse" },
  { mode: "reload", fault: "hang" },
  { mode: "boot", fault: "refuse" },
  { mode: "boot", fault: "hang" },
];

/**
 * What a reloaded trial's page reported as Convex's `ConnectionState` once the network returned:
 * its last `connectionState()`, every state `subscribeToConnectionState` handed it, with the
 * milliseconds from the network's return, and whether the last of those is the one read.
 */
interface Reconnected {
  readonly read: ConnectionState;
  readonly seen: readonly { readonly ms: number; readonly state: string }[];
  readonly delivered: boolean;
}

interface Trial {
  readonly name: string;
  readonly synced: boolean;
  /** Dials the hop saw: the failed first, and those until the device synced. */
  readonly dials: number;
  /** From the hop's raise to the device's `online` and `idle`. */
  readonly ms: number;
  readonly fault?: string;
  readonly reconnected?: Reconnected;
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
 * reach `online` and `idle` with no reload. In a browser, a page also loads with its network down,
 * refused or held unanswered, after replicating (`reloaded-reload-*`) or from a fresh profile
 * (`reloaded-boot-*`), and loads again before it returns: no dial while down, and once it returns
 * `connectionState()` and `subscribeToConnectionState` report the connected socket; and a tab
 * that opens while another leads a connected session (`follower`) reports that socket from its
 * open, with no dial of its own. Counted: the dials the hop saw and the milliseconds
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
    for (const reloaded of this.browser === undefined ? [] : RELOADED) {
      const { name, built } = this.browser ?? { name: "", built: "" };
      const named = `reloaded-${reloaded.mode}-${reloaded.fault}`;
      stage = named;
      const gate = new Gate(new URL(url), reloaded.fault);
      const device = new BrowserReplica(
        name,
        join(stores, `handshake-${run}-${named}`),
        built,
        await gate.open(),
        1,
      );
      const trial = await this.reloaded(named, reloaded.mode, device, gate);
      trials.push(trial.trial);
      failures.push(...trial.failures);
      await device.destroy();
      gate.close();
    }
    if (this.browser !== undefined) {
      stage = "follower";
      const gate = new Gate(new URL(url), "refuse");
      gate.raise();
      const device = new BrowserReplica(
        this.browser.name,
        join(stores, `handshake-${run}-follower`),
        this.browser.built,
        await gate.open(),
        1,
      );
      const trial = await this.follower(device, gate);
      trials.push(trial.trial);
      failures.push(...trial.failures);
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

  /**
   * A page that loaded with the network down, which returns: the device dials nothing while its
   * hint is down, and the page's client must then report the worker's socket as Convex's own
   * client reports its socket after the same history (convex-js `WebSocketManager.connectionState`):
   * connected, `hasEverConnected`, a `connectionCount` of at least one, and every change handed to
   * `subscribeToConnectionState`, the last one the state `connectionState()` reads.
   */
  private async reloaded(
    name: string,
    mode: Reloaded["mode"],
    device: BrowserReplica,
    gate: Gate,
  ): Promise<{ trial: Trial; failures: string[] }> {
    const { settleMs } = this.setting;
    const failures: string[] = [];
    const within = async (waited: Promise<unknown>, what: string): Promise<boolean> => {
      let timer: ReturnType<typeof setTimeout> | undefined;
      const settled = await Promise.race([
        waited.then(() => true),
        new Promise<boolean>((resolve) => {
          timer = setTimeout(() => resolve(false), settleMs);
        }),
      ]);
      clearTimeout(timer);
      if (!settled)
        failures.push(
          `${name}: ${what} did not settle within ${settleMs} ms: ${JSON.stringify(device.state())}`,
        );
      return settled;
    };
    let down = gate.dials;
    if (mode === "boot") await device.open(true, true);
    else {
      gate.raise();
      await device.open(true);
      await within(device.idle(), "the first sync");
      await device.hint(false);
      await within(
        device.reach(({ replication }) => replication.status !== "online"),
        "leaving online",
      );
      gate.lower();
      down = gate.dials;
    }
    const refusal = await device.reload();
    // WebKit may refuse an open whose store files the ended page's worker still held; the page's
    // `online` opens it again (`browser/proxy.ts`), which this trial then waits for.
    const held = refusal?.startsWith("EMBEDDED_STORAGE ConvexEmbeddedStoreHeldError") === true;
    if (refusal !== undefined && !held)
      failures.push(`${name}: the offline reload was refused: ${refusal}`);
    if (!held)
      await within(
        device.reach(
          ({ local, replication }) =>
            local.status !== "starting" && replication.status !== "starting",
        ),
        "the offline reload",
      );
    const before = gate.dials;
    if (before > down)
      failures.push(
        `${name}: the device dialed ${before - down} times while its network hint was down`,
      );
    const back = performance.now();
    gate.raise();
    await device.hint(true);
    const connected = (state: ConnectionState | undefined) =>
      state !== undefined && state.isWebSocketConnected && state.connectionCount > 0;
    const synced = await within(
      Promise.all([device.idle(), device.reach(() => connected(device.convex.at(-1)?.state))]),
      "a connected socket and idle after the network's return",
    );
    const ms = performance.now() - back;
    const read = await device.connection();
    const last = device.convex.at(-1)?.state;
    const seen = device.convex.map(({ at, state }: Observed) => ({
      ms: Math.round(at - back),
      state: `connected ${state.isWebSocketConnected} ever ${state.hasEverConnected} count ${state.connectionCount} retries ${state.connectionRetries}`,
    }));
    const delivered = last !== undefined && JSON.stringify(last) === JSON.stringify(read);
    const dials = gate.dials - before;
    if (!read.isWebSocketConnected || !read.hasEverConnected || read.connectionCount < 1)
      failures.push(
        `${name}: once the network returned connectionState() read ${JSON.stringify(read)}, ${dials} dials, replication ${JSON.stringify(device.state()?.replication)}`,
      );
    if (!delivered)
      failures.push(
        `${name}: subscribeToConnectionState last handed ${JSON.stringify(last)}, connectionState() reads ${JSON.stringify(read)}`,
      );
    console.log(
      `handshake ${this.browser?.name ?? "node"} ${name}: ${synced ? "synced" : "never synced"}, ${before - down} dials while down, ${dials} dials after, ${ms.toFixed(0)} ms from the network's return, connectionState() count ${read.connectionCount} retries ${read.connectionRetries} connected ${read.isWebSocketConnected}; ${seen.length} states handed`,
    );
    for (const { ms: at, state } of seen) console.log(`  +${at} ms ${state}`);
    return {
      trial: {
        name,
        synced,
        dials,
        ms,
        ...(device.fault === undefined ? {} : { fault: device.fault }),
        reconnected: { read, seen, delivered },
      },
      failures,
    };
  }

  /**
   * A tab that opens while another leads the store and its session is connected: its client must
   * report that socket from its open, as the worker reported it before the tab attached, with no
   * dial of its own.
   */
  private async follower(
    device: BrowserReplica,
    gate: Gate,
  ): Promise<{ trial: Trial; failures: string[] }> {
    const { settleMs } = this.setting;
    const name = "follower";
    const failures: string[] = [];
    await device.open(true);
    await device.idle();
    const before = gate.dials;
    const opened = performance.now();
    await device.follow();
    let timer: ReturnType<typeof setTimeout> | undefined;
    const synced = await Promise.race([
      device.idle().then(() => true),
      new Promise<boolean>((resolve) => {
        timer = setTimeout(() => resolve(false), settleMs);
      }),
    ]);
    clearTimeout(timer);
    const ms = performance.now() - opened;
    const read = await device.connection();
    const dials = gate.dials - before;
    if (!synced)
      failures.push(
        `${name}: the tab that followed never read online and idle within ${settleMs} ms: ${JSON.stringify(device.state())}`,
      );
    if (!read.isWebSocketConnected || !read.hasEverConnected || read.connectionCount < 1)
      failures.push(
        `${name}: the tab that followed read connectionState() ${JSON.stringify(read)}`,
      );
    if (dials > 0) failures.push(`${name}: the tab that followed dialed ${dials} times`);
    console.log(
      `handshake ${this.browser?.name ?? "node"} ${name}: ${synced ? "synced" : "never synced"}, ${dials} dials, ${ms.toFixed(0)} ms from the open, connectionState() count ${read.connectionCount} connected ${read.isWebSocketConnected}`,
    );
    return {
      trial: { name, synced, dials, ms },
      failures,
    };
  }
}
