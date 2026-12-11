// node packages/embedded/bench/p2p.ts --pair <kind>,<kind> [--runs 7] [--writes 20] [--gap 300]
//
// Two devices of one user, each the notes demo on a host, link with their deployment cut and
// exchange writes both ways (docs/spec/sync/peers.yaml, Members, Dialed and Return). The deployment
// is a private local backend (`tools/backend.ts`) behind a loopback hop on each port a device dials,
// which the run closes at once for both; the relay its `CONVEX_EMBEDDED_RELAYS` names is the bench's
// stock relay behind a counting `Tap`, so the frames relayed while cut tell a direct link from a
// relayed one with no count from a device. Each host is driven by the same step list
// (`demos/notes/swift/Notes/Drill.swift`, `bench/p2p/device.ts`) and read by the same log lines.
// One JSON line a run goes to stdout and `target/bench/p2p.jsonl`.
import { execFile, spawn, type ChildProcess } from "node:child_process";
import { randomBytes } from "node:crypto";
import {
  appendFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { createServer, connect, type Server, type Socket } from "node:net";
import { tmpdir } from "node:os";
import { join, relative } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath, pathToFileURL } from "node:url";
import { parseArgs, promisify } from "node:util";

import { Backend } from "../../../tools/backend.ts";
import { signingKey } from "./benchkey.ts";
import { Tap } from "./runner/tap.ts";

const ROOT = fileURLToPath(new URL("../../../", import.meta.url));
const TARGET = join(ROOT, "target/p2p");
const CONVEX = join(ROOT, "node_modules/.bin/convex");
const SPACE = "P2P";
const IOS_HOP = 39210;
/** A hang guard for each phase, deciding no outcome but that the phase never ended. */
const PHASE_MS = 180_000;

interface Line {
  at: number;
  message: string;
}

/** The lines one device logged, in order, and the waits on a line still to come. */
class Lines {
  readonly all: Line[] = [];
  private waits: Array<{ match: (line: Line) => boolean; resolve: (line: Line) => void }> = [];

  push(line: Line): void {
    this.all.push(line);
    const [met, open] = [
      this.waits.filter((w) => w.match(line)),
      this.waits.filter((w) => !w.match(line)),
    ];
    this.waits = open;
    for (const wait of met) wait.resolve(line);
  }

  /** The first line from `since` on that `match` accepts, once it is logged. */
  next(match: (line: Line) => boolean, since: number): Promise<Line> {
    const found = this.all.slice(since).find(match);
    if (found !== undefined) return Promise.resolve(found);
    return new Promise((resolve) => this.waits.push({ match, resolve }));
  }
}

/** A device the run drives: launched with steps, its lines read, ended. */
interface Host {
  readonly name: string;
  readonly lines: Lines;
  launch(steps: string[]): Promise<void>;
  close(): Promise<void>;
}

/**
 * Runs `command` to its exit, its output answered. Never a synchronous call: the backend's log, the
 * relay, the tap and the hops are drained by this process's event loop, which a blocked call stops.
 */
const exec = async (
  command: string,
  args: string[],
  options: { cwd?: string; env?: Record<string, string> } = {},
): Promise<string> => {
  const ran = await promisify(execFile)(command, args, {
    cwd: options.cwd ?? ROOT,
    env: { ...process.env, ...options.env },
    maxBuffer: 1 << 28,
  });
  return ran.stdout;
};

const simctl = (...args: string[]): Promise<string> => exec("xcrun", ["simctl", ...args]);

/** The notes app on an iOS simulator of its own, created for the run and deleted after it. */
class IosHost implements Host {
  readonly lines = new Lines();
  private readonly stream: ChildProcess;

  readonly name: string;
  private readonly udid: string;
  private readonly bundle: string;
  private readonly user: string;

  private constructor(name: string, udid: string, bundle: string, user: string) {
    this.name = name;
    this.udid = udid;
    this.bundle = bundle;
    this.user = user;
    this.stream = spawn(
      "xcrun",
      [
        "simctl",
        "spawn",
        udid,
        "log",
        "stream",
        "--style",
        "ndjson",
        "--level",
        "debug",
        "--predicate",
        'subsystem == "dev.convex.embedded.notes"',
      ],
      { stdio: ["ignore", "pipe", "ignore"] },
    );
    createInterface({ input: this.stream.stdout ?? process.stdin }).on("line", (raw) => {
      const line = IosHost.stamped(raw);
      if (line !== undefined) this.lines.push(line);
    });
  }

  static async open(name: string, app: string, user: string): Promise<IosHost> {
    const types = JSON.parse(await simctl("list", "devicetypes", "-j")).devicetypes as Array<{
      identifier: string;
      name: string;
    }>;
    const runtimes = JSON.parse(await simctl("list", "runtimes", "-j")).runtimes as Array<{
      identifier: string;
      isAvailable: boolean;
      platform?: string;
      name: string;
    }>;
    const type = types.find((one) => one.name.startsWith("iPhone"));
    const runtime = runtimes.filter((one) => one.isAvailable && one.name.startsWith("iOS")).at(-1);
    if (type === undefined || runtime === undefined)
      throw new Error("no iPhone simulator type or iOS runtime");
    const udid = (
      await simctl("create", `p2p-${name}-${process.pid}`, type.identifier, runtime.identifier)
    ).trim();
    await simctl("boot", udid);
    await simctl("bootstatus", udid);
    await simctl("install", udid, app);
    const bundle = (
      await exec("plutil", ["-extract", "CFBundleIdentifier", "raw", join(app, "Info.plist")])
    ).trim();
    return new IosHost(name, udid, bundle, user);
  }

  static stamped(raw: string): Line | undefined {
    try {
      const event = JSON.parse(raw);
      const parts = /^(\S+) (\S+?)\.(\d+)([+-]\d\d)(\d\d)$/.exec(event?.timestamp ?? "");
      if (typeof event?.eventMessage !== "string" || parts === null) return undefined;
      const [, day, time, fraction, hours, minutes] = parts;
      return {
        at: Date.parse(`${day}T${time}${hours}:${minutes}`) + Number(`0.${fraction}`) * 1000,
        message: event.eventMessage,
      };
    } catch {
      return undefined;
    }
  }

  async launch(steps: string[]): Promise<void> {
    await simctl(
      "launch",
      "--terminate-running-process",
      this.udid,
      this.bundle,
      "-name",
      this.user,
      "-drill",
      steps.join(","),
    );
  }

  async close(): Promise<void> {
    this.stream.kill();
    await simctl("shutdown", this.udid).catch(() => "");
    await simctl("delete", this.udid);
  }
}

/** The notes demo on Node over the addon (`bench/p2p/device.ts`), its later steps sent on stdin. */
class NodeHost implements Host {
  readonly lines = new Lines();
  private process: ChildProcess | undefined;

  readonly name: string;
  private readonly application: string;
  private readonly store: string;
  private readonly url: string;
  private readonly user: string;

  constructor(name: string, application: string, store: string, url: string, user: string) {
    this.name = name;
    this.application = application;
    this.store = store;
    this.url = url;
    this.user = user;
  }

  async launch(steps: string[]): Promise<void> {
    if (this.process !== undefined) {
      this.process.stdin?.write(`${steps.join(",")}\n`);
      return;
    }
    const device = join(ROOT, "packages/embedded/bench/p2p/device.ts");
    const hook = pathToFileURL(join(ROOT, "packages/embedded/bench/p2p/hook.ts")).href;
    this.process = spawn(
      process.execPath,
      [
        "--import",
        hook,
        device,
        this.application,
        this.store,
        this.url,
        this.user,
        steps.join(","),
      ],
      { stdio: ["pipe", "pipe", "inherit"] },
    );
    createInterface({ input: this.process.stdout ?? process.stdin }).on("line", (raw) => {
      const [at, ...rest] = raw.split(" ");
      if (/^\d+$/.test(at ?? "")) this.lines.push({ at: Number(at), message: rest.join(" ") });
    });
  }

  async close(): Promise<void> {
    this.process?.kill();
  }
}

/** The loopback hop in front of the deployment every device dials: open, or cut for all at once. */
class Hop {
  private readonly live = new Set<Socket>();
  private cut = false;
  private readonly server: Server;

  private readonly target: URL;

  private constructor(target: URL) {
    this.target = target;
    this.server = createServer((inbound) => {
      if (this.cut) return inbound.destroy();
      const outbound = connect(Number(this.target.port), this.target.hostname);
      for (const socket of [inbound, outbound]) {
        this.live.add(socket);
        socket.on("close", () => {
          this.live.delete(socket);
          inbound.destroy();
          outbound.destroy();
        });
        socket.on("error", () => undefined);
      }
      inbound.pipe(outbound);
      outbound.pipe(inbound);
    });
  }

  static async open(target: string, port: number): Promise<Hop> {
    const hop = new Hop(new URL(target));
    await new Promise<void>((listening) => hop.server.listen(port, "127.0.0.1", listening));
    return hop;
  }

  close(cut: boolean): void {
    this.cut = cut;
    if (cut) for (const socket of this.live) socket.destroy();
  }

  end(): void {
    this.close(true);
    this.server.close();
  }
}

const { values } = parseArgs({
  options: {
    pair: { type: "string", default: "ios,ios" },
    runs: { type: "string", default: "7" },
    writes: { type: "string", default: "20" },
    gap: { type: "string", default: "300" },
  },
});
/** What a host is handed: what the run built once, and where it keeps scratch files. */
interface Built {
  app: () => Promise<string>;
  application: () => Promise<string>;
  scratch: string;
}

/**
 * A kind `--pair` names: the port of the hop its device `a` or `b` dials, which a mobile build
 * bakes, and how that device opens for `user` with the hop's URL. The run opens one hop a port and
 * cuts them all at once.
 */
interface Kind {
  port: (name: "a" | "b") => number;
  open: (name: "a" | "b", user: string, hop: string, built: Built) => Promise<Host>;
}

const HOSTS: Record<string, Kind> = {
  // Both simulators run one build, so both dial the port it baked.
  ios: {
    port: () => IOS_HOP,
    open: async (name, user, _hop, built) => IosHost.open(name, await built.app(), user),
  },
  node: {
    port: (name) => (name === "a" ? 39211 : 39212),
    open: async (name, user, hop, built) =>
      new NodeHost(
        name,
        await built.application(),
        join(built.scratch, `${user}-${name}.store`),
        hop,
        user,
      ),
  },
};

const pair = values.pair.split(",");
if (pair.length !== 2 || pair.some((kind) => HOSTS[kind] === undefined))
  throw new Error(`--pair takes two of ${Object.keys(HOSTS).join(", ")}, such as ios,node`);
const [runs, writes, gap] = [values.runs, values.writes, values.gap].map(Number);
const hopUrl = (port: number) => `http://127.0.0.1:${port}`;
mkdirSync(TARGET, { recursive: true });
const scratch = mkdtempSync(join(tmpdir(), "p2p-"));
const keyFile = join(scratch, "pack.pem");
writeFileSync(keyFile, signingKey);

/** The notes app for the simulator, built to dial the hop; the build fails a stale `.env.local`. */
const iosApp = async (): Promise<string> => {
  const derived = join(TARGET, "ios");
  await exec(
    "xcodebuild",
    [
      "-project",
      "demos/notes/swift/Notes.xcodeproj",
      "-scheme",
      "Notes",
      "-sdk",
      "iphonesimulator",
      "-arch",
      "arm64",
      "-configuration",
      "Debug",
      "-derivedDataPath",
      derived,
      "-quiet",
      "build",
      `VITE_CONVEX_URL=${hopUrl(IOS_HOP)}`,
      `CONVEX_EMBEDDED_SIGNING_KEY_FILE=${keyFile}`,
    ],
    {
      env: {
        VITE_CONVEX_URL: hopUrl(IOS_HOP),
        VITE_CONVEX_SITE_URL: "",
        CONVEX_EMBEDDED_SIGNING_KEY_FILE: keyFile,
      },
    },
  );
  const app = join(derived, "Build/Products/Debug-iphonesimulator/Notes.app");
  const baked = readFileSync(join(app, "deployment.txt"), "utf8");
  if (baked !== hopUrl(IOS_HOP))
    throw new Error(
      `the app dials ${baked}, not the hop ${hopUrl(IOS_HOP)}: the repository's .env.local names it`,
    );
  return app;
};

/** The demo's generated module with its pack's key and its device-only modules by absolute URL. */
const nodeApplication = async (): Promise<string> => {
  const out = join(scratch, "app");
  await exec(
    process.execPath,
    [
      join(ROOT, "node_modules/@estifanos-sh/convex-embedded/dist/internal/platform.mjs"),
      "pack",
      join(ROOT, "demos/notes"),
      out,
      "contract",
    ],
    { env: { CONVEX_EMBEDDED_SIGNING_KEY_FILE: keyFile } },
  );
  const contract = pathToFileURL(join(ROOT, "demos/notes/convex/_embedded/contract.ts")).href;
  const local = (name: string) => pathToFileURL(join(ROOT, `demos/notes/local/${name}.ts`)).href;
  const module = join(out, "contract.ts");
  writeFileSync(
    module,
    [
      `export * from ${JSON.stringify(contract)};`,
      `export const packKey = ${JSON.stringify(readFileSync(join(out, "contract.key"), "utf8"))};`,
      `export const localModules = ${JSON.stringify(Object.fromEntries(["attachments", "pins", "recent"].map((n) => [`local/${n}`, local(n)])))};`,
    ].join("\n"),
  );
  return module;
};

const relayed = async (): Promise<{ tap: Tap; end: () => void }> => {
  const binary = join(ROOT, "target/trace/bench-peer");
  if (!existsSync(binary)) await exec("cargo", ["build", "-p", "bench-peer", "--profile", "trace"]);
  const relay = spawn(binary, ["endpoint", "relay"], { stdio: ["pipe", "pipe", "inherit"] });
  const line = await new Promise<string>((resolve, reject) => {
    relay.once("exit", (code) => reject(new Error(`the relay exited ${String(code)}`)));
    createInterface({ input: relay.stdout ?? process.stdin }).once("line", resolve);
  });
  const [ready, url] = line.split(" ");
  if (ready !== "ready" || url === undefined) throw new Error(`the relay said ${line}`);
  const tap = await Tap.open(url);
  return { tap, end: () => (tap.close(), relay.stdin?.end("\n")) };
};

const within = <T>(what: string, waiting: Promise<T>): Promise<T> => {
  let timer: ReturnType<typeof setTimeout> | undefined;
  return Promise.race([
    waiting,
    new Promise<never>((_, reject) => {
      timer = setTimeout(() => reject(new Error(`${what} within ${PHASE_MS} ms`)), PHASE_MS);
    }),
  ]).finally(() => clearTimeout(timer));
};

const done = (host: Host, step: string, since: number) =>
  within(
    `${host.name}: ${step}`,
    host.lines.next((line) => line.message === `drill ${step} done`, since),
  );

/** Per write `i` of `from`, the milliseconds until `to` first showed `i` letters of it. */
const latencies = (from: Host, to: Host, since: number): number[] => {
  const wrote = from.lines.all.slice(since).flatMap((line) => {
    const match = /^drill wrote (\d+)$/.exec(line.message);
    return match === null ? [] : [{ i: Number(match[1]), at: line.at }];
  });
  const saw = to.lines.all.slice(since).flatMap((line) => {
    const match = /^drill saw (\d+)$/.exec(line.message);
    return match === null ? [] : [{ n: Number(match[1]), at: line.at }];
  });
  return wrote.flatMap(({ i, at }) => {
    const seen = saw.find(({ n }) => n >= i);
    return seen === undefined ? [] : [Math.max(0, seen.at - at)];
  });
};

const percentile = (values: number[], p: number): number | null => {
  const sorted = [...values].sort((a, b) => a - b);
  return sorted.length === 0
    ? null
    : (sorted[Math.min(sorted.length - 1, Math.floor(p * sorted.length))] ?? null);
};

/** The letters each page's first block holds, as a device's `dump` line lists them. */
const dumped = (host: Host, since: number): Record<string, number> => {
  const line = host.lines.all
    .slice(since)
    .findLast((one) => one.message.startsWith(`dump ${SPACE}: `));
  const pages: Record<string, number> = {};
  for (const page of (line?.message.slice(`dump ${SPACE}: `.length) ?? "").split(" || ")) {
    const [title = "", texts = ""] = page.split(" => ");
    pages[title] = (texts.split(" / ")[0] ?? "").replace(/[^a-z]/g, "").length;
  }
  return pages;
};

/**
 * Deploys the notes demo to `backend` from a project of its own, as `run.ts` deploys the bench's,
 * so the CLI writes no `.env.local` into the checkout.
 */
const deploy = async (backend: Backend, relays: string): Promise<void> => {
  const project = join(ROOT, "packages/embedded/node_modules/.cache", `p2p-app-${process.pid}`);
  mkdirSync(project, { recursive: true });
  writeFileSync(
    join(project, "package.json"),
    JSON.stringify({ private: true, dependencies: { convex: "*" } }),
  );
  writeFileSync(
    join(project, "convex.json"),
    JSON.stringify({ functions: relative(project, join(ROOT, "demos/notes/convex")) }),
  );
  const options = { cwd: project, env: backend.env };
  await exec(CONVEX, ["dev", "--once", "--typecheck", "disable", "--codegen", "disable"], options);
  await exec(CONVEX, ["env", "set", "CONVEX_EMBEDDED_RELAYS", relays], options);
  rmSync(project, { recursive: true, force: true });
};

const relay = await relayed();
const backend = await Backend.open(`p2p-${process.pid}`, CONVEX, ROOT);
const ports = [
  ...new Set(pair.flatMap((kind) => [HOSTS[kind]?.port("a"), HOSTS[kind]?.port("b")])),
].filter((port) => port !== undefined);
const hops = await Promise.all(ports.map((port) => Hop.open(backend.url, port)));
const cut = (closed: boolean) => {
  for (const hop of hops) hop.close(closed);
};
try {
  await deploy(backend, relay.tap.url);
  const once = (make: () => Promise<string>): (() => Promise<string>) => {
    let made: Promise<string> | undefined;
    return () => (made ??= make());
  };
  const built: Built = { app: once(iosApp), application: once(nodeApplication), scratch };
  if (pair.includes("ios")) await built.app();
  if (pair.includes("node")) await built.application();
  const report = join(ROOT, "target/bench/p2p.jsonl");
  mkdirSync(join(ROOT, "target/bench"), { recursive: true });
  for (let at = 1; at <= runs; at++) {
    const user = `p2p${at}${randomBytes(3).toString("hex")}`;
    const [a, b] = await Promise.all(
      (["a", "b"] as const).map((name, index) => {
        const kind = HOSTS[pair[index] ?? ""];
        return kind?.open(name, user, hopUrl(kind.port(name)), built);
      }),
    );
    if (a === undefined || b === undefined) throw new Error("two hosts");
    const result: Record<string, unknown> = { run: at, pair: pair.join(","), writes, gap };
    cut(false);
    try {
      const mine = { a: "A notes", b: "B notes" };
      const seed = [
        `made:shared|${SPACE}`,
        `page:${SPACE}|${mine.a}|-`,
        `page:${SPACE}|${mine.b}|-`,
        "idle",
        "request",
      ];
      await a.launch(seed);
      await done(a, "request", 0);
      await b.launch(["request"]);
      const asked = await within(
        "b: request",
        b.lines.next((line) => /^drill request /.test(line.message), 0),
      );
      const request = asked.message.slice("drill request ".length);
      result.requested = request !== "none";
      const marks = { a: a.lines.all.length, b: b.lines.all.length };
      const exchange = (own: string, theirs: string) =>
        `exchange:${own}|${theirs}|${writes}|${gap}`;
      const tail = (own: string, theirs: string) => [
        "idle",
        "linked",
        "offline",
        exchange(own, theirs),
        "idle",
        "dump",
      ];
      await a.launch([`unlock:${request}`, ...tail(mine.a, mine.b)]);
      const unlocked = await within(
        "a: unlock",
        a.lines.next((line) => /^drill unlock /.test(line.message), marks.a),
      );
      result.unlock = unlocked.message.slice("drill unlock ".length);
      const approved = Date.now();
      await b.launch(["unlocked", ...tail(mine.b, mine.a)]);
      await done(b, "unlocked", marks.b);
      result.approveMs = Date.now() - approved;
      const linkedAt = Date.now();
      await Promise.all([done(a, "linked", marks.a), done(b, "linked", marks.b)]);
      result.linkMs = Date.now() - linkedAt;
      const before = { up: relay.tap.tapped.up.frames, down: relay.tap.tapped.down.frames };
      cut(true);
      const cutAt = Date.now();
      await Promise.all([
        done(a, exchange(mine.a, mine.b), marks.a),
        done(b, exchange(mine.b, mine.a), marks.b),
      ]);
      result.exchangeMs = Date.now() - cutAt;
      result.relayFrames =
        relay.tap.tapped.up.frames - before.up + relay.tap.tapped.down.frames - before.down;
      result.path = Number(result.relayFrames) < writes ? "direct" : "relay";
      cut(false);
      const restored = Date.now();
      await Promise.all([done(a, "dump", marks.a), done(b, "dump", marks.b)]);
      result.restoreMs = Date.now() - restored;
      const ab = latencies(a, b, 0);
      const ba = latencies(b, a, 0);
      result.aToB = { crossed: ab.length, p50: percentile(ab, 0.5), max: percentile(ab, 1) };
      result.bToA = { crossed: ba.length, p50: percentile(ba, 0.5), max: percentile(ba, 1) };
      result.landed = { a: dumped(a, marks.a), b: dumped(b, marks.b) };
      const held = [result.landed.a, result.landed.b].flatMap((pages) => [
        pages[mine.a],
        pages[mine.b],
      ]);
      result.pass = ab.length === writes && ba.length === writes && held.every((n) => n === writes);
    } catch (error) {
      result.pass = false;
      result.error = error instanceof Error ? error.message : String(error);
      result.tail = {
        a: a.lines.all.slice(-8).map((l) => l.message),
        b: b.lines.all.slice(-8).map((l) => l.message),
      };
    } finally {
      await Promise.all([a.close(), b.close()]);
    }
    const line = JSON.stringify(result);
    process.stdout.write(`${line}\n`);
    appendFileSync(report, `${line}\n`);
  }
} finally {
  for (const hop of hops) hop.end();
  relay.end();
  await backend.close();
}
