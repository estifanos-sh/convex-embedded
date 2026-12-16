import { type ChildProcess, execFileSync, fork, spawn } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { readFile } from "node:fs/promises";
import { createServer, type Server } from "node:http";
import { tmpdir } from "node:os";
import { extname, join, normalize } from "node:path";
import { createInterface, type Interface } from "node:readline";

import { type Browser, type BrowserContext, chromium, webkit } from "playwright";

import { NEARBY, STOCK } from "../spoken.ts";
import { record } from "./json.ts";

/**
 * The longest any one wait of the check may take before it fails: a hang guard for the harness,
 * never a product clock.
 */
const GUARD = 120_000;

/** The token the bench's gated relay admits (`bench/peer/src/endpoint/stock.rs`, `TOKEN`). */
const TOKEN = "bench token/1";

/** One report of a subject (`bench/nearby.ts`), as it sends it. */
interface Report {
  readonly kind: string;
  readonly key?: string;
  readonly link?: number;
  readonly dialed?: boolean;
  readonly ended?: string;
  readonly down?: string;
  readonly addresses?: number;
  readonly port?: number;
  readonly frames?: number;
  readonly blocks?: number;
  readonly allocated?: number;
  readonly inTask?: string;
  readonly afterClose?: number;
  readonly threw?: boolean;
  readonly redialed?: boolean;
  readonly relayed?: boolean;
}

function decodeReport(report: unknown): Report | undefined {
  if (!record(report) || typeof report.kind !== "string") return undefined;
  const text = (field: unknown): string | undefined =>
    typeof field === "string" ? field : undefined;
  const number = (field: unknown): number | undefined =>
    typeof field === "number" ? field : undefined;
  return {
    kind: report.kind,
    key: text(report.key),
    link: number(report.link),
    dialed: typeof report.dialed === "boolean" ? report.dialed : undefined,
    ended: text(report.ended),
    down: text(report.down),
    addresses: number(report.addresses),
    port: number(report.port),
    frames: number(report.frames),
    blocks: number(report.blocks),
    allocated: number(report.allocated),
    inTask: text(report.inTask),
    afterClose: number(report.afterClose),
    threw: typeof report.threw === "boolean" ? report.threw : undefined,
    redialed: typeof report.redialed === "boolean" ? report.redialed : undefined,
    relayed: typeof report.relayed === "boolean" ? report.relayed : undefined,
  };
}

/** One subject, a Node process or a browser's page, and the reports it sent that no wait took yet. */
class Device {
  readonly reports: Report[] = [];
  private readonly waiting = new Set<() => void>();
  private ended = false;
  key = "";
  readonly name: string;
  private readonly send: (order: Record<string, unknown>) => void;

  constructor(name: string, send: (order: Record<string, unknown>) => void) {
    this.name = name;
    this.send = send;
  }

  /** A subject process, whose messages are its reports. */
  static process(name: string, process: ChildProcess): Device {
    const device = new Device(name, (order) => process.send(order));
    process.on("message", (message) => device.report(message));
    process.on("exit", () => device.end());
    return device;
  }

  report(message: unknown): void {
    const report = decodeReport(message);
    if (report === undefined) return;
    this.reports.push(report);
    for (const wake of this.waiting) wake();
  }

  end(): void {
    this.ended = true;
    for (const wake of this.waiting) wake();
  }

  /** The first report `wanted` takes, removed; the check fails if the subject ends first. */
  take(what: string, wanted: (report: Report) => boolean): Promise<Report> {
    return new Promise((resolve, reject) => {
      const guard = setTimeout(() => {
        this.waiting.delete(look);
        reject(new Error(`nearby: ${this.name} never reported ${what}`));
      }, GUARD);
      const look = (): void => {
        const at = this.reports.findIndex(wanted);
        const found = this.reports[at];
        if (found !== undefined) {
          this.reports.splice(at, 1);
          clearTimeout(guard);
          this.waiting.delete(look);
          resolve(found);
        } else if (this.ended) {
          clearTimeout(guard);
          this.waiting.delete(look);
          reject(new Error(`nearby: ${this.name} ended before ${what}`));
        }
      };
      this.waiting.add(look);
      look();
    });
  }

  order(order: Record<string, unknown>): void {
    this.send(order);
  }
}

const TYPES: Record<string, string> = {
  ".html": "text/html",
  ".js": "text/javascript",
  ".wasm": "application/wasm",
};

const INDEX = '<!doctype html><meta charset="utf-8"><script type="module" src="/page.js"></script>';

/**
 * The browser devices' origin: the built page and its worker, and under `/module/` the browser
 * module the worker instantiates, from `module`.
 */
class Origin {
  private readonly server: Server;
  readonly url: string;

  private constructor(server: Server, url: string) {
    this.server = server;
    this.url = url;
  }

  static async open(page: string, module: string): Promise<Origin> {
    const server = createServer((request, response) => {
      const path = (request.url ?? "/").split("?")[0] ?? "/";
      if (path === "/") {
        response.setHeader("Content-Type", "text/html");
        response.end(INDEX);
        return;
      }
      const [root, rest] = path.startsWith("/module/")
        ? [normalize(module), path.slice("/module".length)]
        : [normalize(page), path];
      const file = normalize(join(root, rest));
      if (!file.startsWith(root)) {
        response.statusCode = 404;
        response.end();
        return;
      }
      readFile(file).then(
        (body) => {
          response.setHeader("Content-Type", TYPES[extname(file)] ?? "application/octet-stream");
          response.end(body);
        },
        () => {
          response.statusCode = 404;
          response.end();
        },
      );
    });
    await new Promise<void>((listening) => server.listen(0, "127.0.0.1", listening));
    const address = server.address();
    if (typeof address !== "object" || address === null)
      throw new Error("nearby: the page server has no port");
    return new Origin(server, `http://127.0.0.1:${address.port}/`);
  }

  close(): void {
    this.server.close();
  }
}

/** A browser device: one page of `browser`, its worker running the module's endpoint. */
async function tab(
  name: string,
  browser: Browser | BrowserContext,
  origin: Origin,
): Promise<Device> {
  const page = await browser.newPage();
  const device = new Device(name, (order) => {
    void page.evaluate((given) => globalThis.relayedOrder(given as never), order);
  });
  await page.exposeBinding("relayedTold", (_source, report: unknown) => device.report(report));
  page.on("close", () => device.end());
  page.on("console", (message) => {
    if (message.type() === "error") console.log(`nearby ${name}: ${message.text()}`);
  });
  await page.goto(origin.url);
  return device;
}

/** A process of the bench's endpoint gate, spoken to a line at a time. */
class Lines {
  private readonly lines: Interface;
  private readonly queued: string[] = [];
  private readonly waiting = new Set<() => void>();
  readonly process: ChildProcess;

  constructor(process: ChildProcess) {
    this.process = process;
    this.lines = createInterface({ input: process.stdout ?? globalThis.process.stdin });
    this.lines.on("line", (line) => {
      this.queued.push(line);
      for (const wake of this.waiting) wake();
    });
  }

  line(): Promise<string> {
    return new Promise((resolve, reject) => {
      const guard = setTimeout(() => reject(new Error("nearby: the peers went quiet")), GUARD);
      const look = (): void => {
        const line = this.queued.shift();
        if (line === undefined) return;
        clearTimeout(guard);
        this.waiting.delete(look);
        resolve(line);
      };
      this.waiting.add(look);
      look();
    });
  }

  say(line: string): void {
    this.process.stdin?.write(`${line}\n`);
  }
}

/**
 * The `nearby` product check (docs/spec/sync/peers.yaml, Members, Book, Advertised and Dialed): two
 * Node subjects on the addon, whose books hold both keys as their partition's directory, each
 * advertising its endpoint by DNS-SD and browsing for the wanted set its core derives, find each
 * other's key in their stores' books, then one dials the other by key alone: once at
 * the local addresses its book holds with no relay reaching it, once through a local `iroh-relay`
 * with none. Each link
 * opens with the peer's key proven by TLS on both ends. No deployment takes part.
 */
export class NearbyCheck {
  private readonly bench: string;
  private readonly subject: string;
  private readonly addon: string;
  private readonly page: string | undefined;
  private readonly module: string | undefined;
  private readonly counted: string | undefined;

  /**
   * `page` is the built browser device (`bench/relayed.config.ts`), `module` the browser module's
   * directory and `counted` its `--heap` build's; without them only the Node subjects run.
   */
  constructor(
    bench: string,
    subject: string,
    addon: string,
    page?: string,
    module?: string,
    counted?: string,
  ) {
    this.bench = bench;
    this.subject = subject;
    this.addon = addon;
    this.page = page;
    this.module = module;
    this.counted = counted;
  }

  /** `dialer` dials `acceptor`'s key through the relay; both ends prove the other's key. */
  private async link(dialer: Device, acceptor: Device): Promise<boolean> {
    dialer.order({ kind: "dial", key: acceptor.key, relayOnly: true });
    const dialed = await dialer.take(`a link to ${acceptor.name}`, (report) => {
      return report.kind === "opened" || report.kind === "ended";
    });
    const accepted = await acceptor.take(`a link from ${dialer.name}`, (report) => {
      return report.kind === "opened" && report.dialed === false && report.key === dialer.key;
    });
    const opened =
      dialed.kind === "opened" &&
      dialed.key === acceptor.key &&
      dialed.dialed === true &&
      accepted.key === dialer.key;
    console.log(
      `gate nearby ${dialer.name} to ${acceptor.name} (relay): ${opened ? "pass" : "FAIL"} (${dialer.name} ${dialed.kind} ${dialed.ended ?? ""}, ${acceptor.name} proved ${accepted.key === dialer.key ? dialer.name : "another key"})`,
    );
    return opened;
  }

  /** `closer`'s endpoint closes; each device it linked hears its link end closed, not lost. */
  private async closed(closer: Device, linked: readonly Device[]): Promise<boolean> {
    closer.order({ kind: "close" });
    let pass = true;
    for (const device of linked) {
      const ended = await device.take(`${closer.name}'s close`, (report) => {
        return report.kind === "ended";
      });
      const heard = ended.ended === "closed";
      console.log(
        `gate nearby ${closer.name} closes, ${device.name} hears it: ${heard ? "pass" : "FAIL"} (${ended.ended ?? ""})`,
      );
      pass &&= heard;
    }
    return pass;
  }

  /**
   * `links` stock iroh peers dial the browser's endpoint by key through the relay and echo
   * `frames` 64-byte frames off it in all; the module's allocations a frame relayed, read off its
   * counting allocator around the echo.
   */
  private async relayed(
    device: Device,
    key: string,
    relay: string,
    links: number,
    frames: number,
  ): Promise<void> {
    const peers = new Lines(
      spawn(
        this.bench,
        ["endpoint", "peer", "relay", `${links}`, `${frames}`, "64", key, "0", relay],
        { stdio: ["pipe", "pipe", "inherit"] },
      ),
    );
    try {
      if ((await peers.line()) !== "ready") throw new Error("nearby: the peers were not ready");
      device.order({ kind: "heap" });
      const before = await device.take("its heap", (report) => report.kind === "heap");
      peers.say("go");
      if ((await peers.line()) !== "done") throw new Error("nearby: the peers did not finish");
      device.order({ kind: "heap" });
      const after = await device.take("its heap", (report) => report.kind === "heap");
      const received = (after.frames ?? 0) - (before.frames ?? 0);
      const blocks = ((after.blocks ?? 0) - (before.blocks ?? 0)) / frames;
      const bytes = ((after.allocated ?? 0) - (before.allocated ?? 0)) / frames;
      console.log(
        `{"how":"browser-relay","links":${links},"frames":${frames},"chunks":${received},"allocations":${blocks.toFixed(3)},"allocated":${bytes.toFixed(1)}}`,
      );
      peers.say("end");
    } finally {
      peers.process.stdin?.end();
    }
  }

  async run(): Promise<boolean> {
    const relay = spawn(this.bench, ["endpoint", "relay"], { stdio: ["pipe", "pipe", "inherit"] });
    const devices: Device[] = [];
    const processes: ChildProcess[] = [];
    const browsers: Browser[] = [];
    // WebKit gives OPFS, which the page's store opens on, only to a persistent context.
    const contexts: BrowserContext[] = [];
    const profiles: string[] = [];
    const origins: Origin[] = [];
    try {
      const { url, gated } = await this.ready(relay);
      // Each device first opens to learn its key, then its book takes both keys as its
      // partition's directory answers them, and it opens again. The addon's store stands signed
      // out in the partition its empty selector key names.
      const stores: string[] = [];
      const keys: string[] = [];
      for (const name of ["a", "b"]) {
        const store = join(mkdtempSync(join(tmpdir(), `nearby-${name}-`)), "store.db");
        execFileSync(this.bench, ["book", "lay", store], { stdio: "inherit" });
        const process = fork(this.subject, [this.addon, url, store], { stdio: "inherit" });
        const device = Device.process(name, process);
        keys.push((await device.take("its key", (report) => report.kind === "key")).key ?? "");
        const exited = new Promise((resolve) => process.once("exit", resolve));
        device.order({ kind: "close" });
        await exited;
        stores.push(store);
      }
      for (const [at, name] of ["a", "b"].entries()) {
        const store = stores[at] ?? "";
        execFileSync(this.bench, ["book", "members", store, "", ...keys], { stdio: "inherit" });
        const process = fork(this.subject, [this.addon, url, store], { stdio: "inherit" });
        processes.push(process);
        devices.push(Device.process(name, process));
      }
      const [a, b] = devices;
      if (a === undefined || b === undefined) return false;
      for (const device of devices) {
        const keyed = await device.take("its key", (report) => report.kind === "key");
        device.key = keyed.key ?? "";
        console.log(`nearby ${device.name}: key ${device.key.slice(0, 16)}… port ${keyed.port}`);
      }
      for (const [device, other] of [
        [a, b],
        [b, a],
      ] as const) {
        const found = await device.take(`${other.name}'s key in its book`, (report) => {
          return report.kind === "found" && report.key === other.key;
        });
        console.log(
          `nearby ${device.name}: book holds ${other.name} at ${found.addresses} addresses`,
        );
      }
      let pass = true;
      for (const relayOnly of [false, true]) {
        const how = relayOnly ? "relay" : "local";
        a.order({ kind: "dial", key: b.key, relayOnly });
        const dialing = await a.take("its dial", (report) => report.kind === "dialed");
        const dialed = await a.take(`a ${how} link to b`, (report) => {
          return report.kind === "opened" || report.kind === "ended";
        });
        const accepted = await b.take(`a ${how} link from a`, (report) => {
          return report.kind === "opened" && report.dialed === false;
        });
        const opened =
          dialed.kind === "opened" &&
          dialed.key === b.key &&
          dialed.dialed === true &&
          accepted.key === a.key;
        pass &&= opened;
        console.log(
          `gate nearby ${how}: ${opened ? "pass" : "FAIL"} (dialed at ${dialing.addresses} book addresses; a ${dialed.kind} ${dialed.ended ?? ""}, b proved ${accepted.key === a.key ? "a" : "another key"})`,
        );
      }
      const page = this.page;
      const module = this.module;
      const counted = this.counted;
      if (page === undefined || module === undefined || counted === undefined) return pass;
      const origin = await Origin.open(page, module);
      origins.push(origin);
      const tabs: Device[] = [];
      const opened = await chromium.launch({ headless: true });
      browsers.push(opened);
      const profile = mkdtempSync(join(tmpdir(), "nearby-webkit-"));
      profiles.push(profile);
      const persistent = await webkit.launchPersistentContext(profile, { headless: true });
      contexts.push(persistent);
      for (const [name, browser] of [
        ["chromium", opened],
        ["webkit", persistent],
      ] as const) {
        const device = await tab(name, browser, origin);
        device.order({ kind: "open", relay: url, runtime: NEARBY });
        device.key = (await device.take("its key", (report) => report.kind === "key")).key ?? "";
        await device.take("the relay's handshake", (report) => report.kind === "relayed");
        console.log(`nearby ${name}: key ${device.key.slice(0, 16)}… relayed`);
        tabs.push(device);
      }
      const [inChromium, inWebkit] = tabs;
      if (inChromium === undefined || inWebkit === undefined) return false;
      const [first] = browsers;
      if (first === undefined) return false;
      const admitted = await this.gated(first, origin, gated);
      const reentered = await this.reentry(first, origin, url);
      pass &&= admitted && reentered;
      for (const [dialer, acceptor] of [
        [inChromium, b],
        [inWebkit, b],
        [inChromium, inWebkit],
      ] as const) {
        const linked = await this.link(dialer, acceptor);
        pass &&= linked;
      }
      pass &&= await this.closed(inWebkit, [b, inChromium]);
      const heap = await Origin.open(page, counted);
      origins.push(heap);
      const counting = await tab("chromium heap", first, heap);
      counting.order({ kind: "open", relay: url, runtime: STOCK });
      const key = (await counting.take("its key", (report) => report.kind === "key")).key ?? "";
      await counting.take("the relay's handshake", (report) => report.kind === "relayed");
      counting.order({ kind: "echo" });
      for (const [links, frames] of [
        [8, 1_000],
        [8, 10_000],
        [80, 10_000],
      ] as const)
        await this.relayed(counting, key, url, links, frames);
      return pass;
    } finally {
      for (const device of devices) device.order({ kind: "close" });
      for (const process of processes) process.kill();
      for (const browser of browsers) await browser.close().catch(() => undefined);
      for (const context of contexts) await context.close().catch(() => undefined);
      for (const profile of profiles) rmSync(profile, { recursive: true, force: true });
      for (const origin of origins) origin.close();
      relay.stdin?.end("\n");
    }
  }

  /**
   * A browser device reaches a stock relay that admits only its token, which a page's WebSocket
   * carries as the `token` query parameter, and one with none is denied (docs/spec/sync/peers.yaml, Dialed).
   */
  private async gated(browser: Browser, origin: Origin, gated: string): Promise<boolean> {
    const admitted = await tab("chromium gated", browser, origin);
    admitted.order({ kind: "open", relay: gated, token: TOKEN, runtime: NEARBY });
    const relayed = await admitted.take("the gated relay's handshake", (report) => {
      return report.kind === "relayed" || report.kind === "down";
    });
    const refused = await tab("chromium refused", browser, origin);
    refused.order({ kind: "open", relay: gated, runtime: NEARBY });
    const denied = await refused.take("the gated relay's refusal", (report) => {
      return report.kind === "relayed" || report.kind === "down";
    });
    admitted.order({ kind: "close" });
    refused.order({ kind: "close" });
    const pass = relayed.kind === "relayed" && denied.down === "denied";
    console.log(
      `gate nearby chromium gated relay: ${pass ? "pass" : "FAIL"} (with its token ${relayed.kind} ${relayed.down ?? ""}, without ${denied.kind} ${denied.down ?? ""})`,
    );
    return pass;
  }

  /**
   * The worker's endpoint re-entered from its listeners, and a socket the browser refuses to
   * construct (`bench/relayed/worker.ts`, `reentry`).
   */
  private async reentry(browser: Browser, origin: Origin, relay: string): Promise<boolean> {
    const device = await tab("chromium reentry", browser, origin);
    device.order({ kind: "reentry", relay });
    const told = await device.take("its re-entry", (report) => {
      return report.kind === "reentry" && report.inTask !== undefined;
    });
    const queued = told.inTask === "1,2" && told.afterClose === 0;
    const redialed = told.threw === false && told.redialed === true;
    const relayed = redialed
      ? (await device.take("the redialed socket's relay", (report) => report.relayed === true))
          .relayed === true
      : false;
    const pass = queued && redialed && relayed;
    console.log(
      `gate nearby chromium reentry: ${pass ? "pass" : "FAIL"} (dialed ${told.inTask} in one task, ${told.afterClose} heard after close; refused socket ${told.threw ? "threw out of open" : "closed"}, ${told.redialed ? "redialed" : "never redialed"}${relayed ? ", relayed" : ""})`,
    );
    return pass;
  }

  /** The relay's plain URL and its gated one's, from the line it prints once it serves. */
  private ready(relay: ChildProcess): Promise<{ url: string; gated: string }> {
    return new Promise((resolve, reject) => {
      const guard = setTimeout(() => reject(new Error("nearby: the relay never served")), GUARD);
      const lines = createInterface({ input: relay.stdout ?? process.stdin });
      lines.once("line", (line) => {
        clearTimeout(guard);
        const [, url, , , gated] = line.split(" ");
        if (url === undefined || gated === undefined)
          reject(new Error(`nearby: the relay printed ${line}`));
        else resolve({ url, gated });
      });
      relay.once("exit", () => reject(new Error("nearby: the relay exited")));
    });
  }
}
