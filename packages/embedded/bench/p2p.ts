// node packages/embedded/bench/p2p.ts --pair <kind>,<kind> [--runs 7] [--writes 20] [--gap 300] [--logs]
//
// Two devices, each the notes demo on a host, link with their deployment cut and exchange writes
// both ways (docs/spec/sync/peers.yaml, Members, Dialed and Return). The deployment
// is a private local backend (`tools/backend.ts`) behind a loopback hop on each port a device dials,
// which the run closes at once for both; the relay its `CONVEX_EMBEDDED_RELAYS` names is the bench's
// stock relay, whose bytes carried while cut tell a direct link from a relayed one with no count
// from a device. Each host is driven by the same step list
// (`demos/notes/swift/Notes/Drill.swift`, `bench/p2p/device.ts`) and read by the same log lines.
// Each app is its bench build: release's code plus the drill, which no shipped build carries
// (Swift's Bench configuration, Kotlin's `bench` build type, React Native's `EXPO_PUBLIC_DRILL`).
// Each device signs in by passkey as the shipped apps do. The two are one user, the second device
// unlocked by the first, when `b` is the Node host, which signs with the passkey its user's first
// device wrote (`bench/p2p/passkey.ts`), as a synced password manager hands it to a second phone.
// A pair whose `b` is an iOS simulator is two users, `b` joining `a`'s space by an invite: a
// simulator signs up through the bench's provider (`bench/p2p/provider.ts`), but no simulator
// runtime can assert a passkey, so the same user on two iPhones is a real-device check
// (`demos/notes/README.md`). Other pairs are one user.
// After the exchange, on node,node, `a` presses Enter at the end of its block, and every answer `b`
// gives of that page must show each row once under its author's `_creationTime`
// (docs/spec/sync/peers.yaml, Placed). Only the Node drill has the split step and logs each answer's
// rows, so the other pairs skip it.
// One JSON line a run goes to stdout and `target/bench/p2p.jsonl`.
//
// Across two machines, one mode of the same run: the machine reachable from both (an orb behind
// public portals) runs `--pair <a>,<b> --meet <port>,<url> --relay <port>,<url>`, which holds the
// backend and relay and answers both devices' traffic at the meeting point (`bench/p2p/meet.ts`),
// and each device's machine runs `--agent <url> --side a|b --pair <kind>`, its hop in front of
// that point.
import { spawn, type ChildProcess } from "node:child_process";
import { randomBytes } from "node:crypto";
import {
  appendFileSync,
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import {
  createServer as createHttpServer,
  request as httpRequest,
  type IncomingMessage,
  type Server as HttpServer,
  type ServerResponse,
} from "node:http";
import { request as httpsRequest } from "node:https";
import { connect, type Socket } from "node:net";
import { connect as tlsConnect } from "node:tls";
import { tmpdir } from "node:os";
import { dirname, join, relative } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath, pathToFileURL } from "node:url";
import { parseArgs } from "node:util";

import { Backend } from "../../../tools/backend.ts";
import { signingKey } from "./benchkey.ts";
import { exec, Lines, logged, type Host, type Line, type SignedUp } from "./p2p/host.ts";
import { Agent, Meet } from "./p2p/meet.ts";
import { AndroidHost, Builds, kotlinDrill, nativeDrill, type Signer } from "./p2p/mobile.ts";
import { PASSKEYS } from "./p2p/passkey.ts";
import { Provider } from "./p2p/provider.ts";

const ROOT = fileURLToPath(new URL("../../../", import.meta.url));
const TARGET = join(ROOT, "target/p2p");
const CONVEX = join(ROOT, "node_modules/.bin/convex");
const SPACE = "P2P";
/** The page `--minted` has `a` write with its own socket cut. */
const MINTED = "D notes";
/** The pages `--between` has `a` write: the one `b` opens second, and the one whose frames `b`
 * holds between its two answers. */
const SECOND = "H notes";
const BETWEEN = "G notes";
const IOS_HOP = 39210;
/**
 * The relying party every device of a run signs in to: `127.0.0.1.nip.io` resolves to loopback
 * without editing `/etc/hosts`, so a simulator reaches the bench's HTTPS well-known server on 443
 * directly, and the Node host's software passkey (`bench/p2p/passkey.ts`) answers from its origin.
 */
const RP_ID = "127.0.0.1.nip.io";
const RP_ORIGIN = `https://${RP_ID}`;
/** A hang guard for each phase, deciding no outcome but that the phase never ended. */
const PHASE_MS = 180_000;

const LETTERS = "abcdefghijklmnopqrstuvwxyz";

/**
 * A host's renders of the other device's block since `from`, judged against the versions the
 * deployment can hold of it (docs/spec/sync/peers.yaml, Released; Principle 4): its writer appends
 * letters in order and its pushes land in order, so each version is `-` and a prefix of them, and
 * a render that is no such prefix is `wrong`. Offline the render is the room's value and never
 * goes back. From the deployment's return, at line `returned`, the row's first answer switches it
 * to the deployment's copy, which may be an earlier version than the room showed; each answer
 * after is a later version, so a render below the one before it went `back`.
 */
const judged = (
  lines: readonly Line[],
  from: number,
  returned: number,
  writes: number,
): { back: number; wrong: number } => {
  let shown = writes;
  let switched = false;
  let back = 0;
  let wrong = 0;
  lines.forEach((line, at) => {
    if (at < from) return;
    const match = /^drill shows (\d+) (.*)$/.exec(line.message);
    if (match === null) return;
    const letters = Number(match[1]);
    if (match[2] !== `-${LETTERS.repeat(Math.ceil(letters / LETTERS.length)).slice(0, letters)}`)
      wrong += 1;
    const switching = at >= returned && !switched;
    switched ||= at >= returned;
    if (letters < shown && !switching) back += 1;
    shown = letters;
  });
  return { back, wrong };
};

/**
 * A host's answers of the other device's page since `from` that show a row other than once under
 * its author's `_creationTime` (docs/spec/sync/peers.yaml, Placed): a row whose `_creationTime` is 0,
 * an id twice, or more rows than the page holds blocks, one before line `split` and two from it,
 * and `added` more where the run wrote blocks there.
 */
const doubled = (lines: readonly Line[], from: number, split: number, added = 0): number =>
  lines.filter((line, at) => {
    if (at < from || !line.message.startsWith("drill rows ")) return false;
    const rows: Array<{ id: string; creationTime: number }> = JSON.parse(
      line.message.slice("drill rows ".length),
    );
    return (
      rows.some((row) => row.creationTime === 0) ||
      new Set(rows.map((row) => row.id)).size < rows.length ||
      rows.length > (at < split ? 1 : 2) + added
    );
  }).length;

const simctl = (...args: string[]): Promise<string> => exec("xcrun", ["simctl", ...args]);

/** The launch arguments that sign an app in as `user` and run `steps`. */
type Drilled = (user: string, steps: string[]) => string[];

/** The Swift app signs in by `-name`; React Native's drill by its first step. */
const swift: Drilled = (user, steps) => ["-name", user, "-drill", steps.join(",")];
const reactNative: Drilled = (user, steps) => ["-drill", [`name:${user}`, ...steps].join(",")];

/** The notes app on an iOS simulator of its own, created for the run and deleted after it. */
class IosHost implements Host {
  readonly lines = new Lines();
  private readonly stream: ChildProcess;

  readonly name: string;
  private readonly udid: string;
  private readonly bundle: string;
  private readonly user: string;
  private readonly drill: Drilled;
  private readonly provider: Provider;
  /** How far the app's launches got: its first launch signs up through the passkey sheet. */
  private stage: { kind: "unlaunched" } | { kind: "launched" } | ({ kind: "signedUp" } & SignedUp) =
    { kind: "unlaunched" };

  private constructor(
    name: string,
    udid: string,
    bundle: string,
    user: string,
    drill: Drilled,
    provider: Provider,
  ) {
    this.name = name;
    this.udid = udid;
    this.bundle = bundle;
    this.user = user;
    this.drill = drill;
    this.provider = provider;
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
      if (line === undefined) return;
      // Each drill step as it ends, the first write, and every refusal, so a run that waits names
      // the app's last step.
      if (/^drill (.* done$|signin |wrote 1\b|.*(failed|refused))/.test(line.message))
        process.stderr.write(`ios ${name} ${udid}: ${line.message.slice(0, 200)}\n`);
      this.lines.push(line);
    });
  }

  static async open(
    name: string,
    app: string,
    user: string,
    provider: Provider,
    drill: Drilled = swift,
  ): Promise<IosHost> {
    // Each step of a simulator's setup named as it starts, so a run that waits names its step;
    // one simulator's whole setup, from its creation, before or after the other's
    // (`Provider.alone`), and a setup that fails deletes the simulator it created.
    const bundle = (
      await exec("plutil", ["-extract", "CFBundleIdentifier", "raw", join(app, "Info.plist")])
    ).trim();
    process.stderr.write(`ios ${name}: queued\n`);
    const udid = await provider.alone(async () => {
      const runtimes = JSON.parse(await simctl("list", "runtimes", "-j")).runtimes as Array<{
        identifier: string;
        isAvailable: boolean;
        name: string;
        supportedDeviceTypes?: Array<{ identifier: string; name: string }>;
      }>;
      const runtime = runtimes
        .filter((one) => one.isAvailable && one.name.startsWith("iOS"))
        .at(-1);
      // A runtime boots only the device types it lists, so the type comes from the chosen runtime.
      const type = runtime?.supportedDeviceTypes?.find((one) => one.name.startsWith("iPhone"));
      if (type === undefined || runtime === undefined)
        throw new Error("no iPhone simulator type or iOS runtime");
      const made = (
        await simctl("create", `p2p-${name}-${process.pid}`, type.identifier, runtime.identifier)
      ).trim();
      const stage = (what: string) => process.stderr.write(`ios ${name} ${made}: ${what}\n`);
      try {
        stage("boot");
        await simctl("boot", made);
        stage("bootstatus");
        await simctl("bootstatus", made);
        stage("prepare");
        await provider.prepare(made, stage);
        stage("install");
        await provider.install(made, app);
        stage("ready");
        return made;
      } catch (error) {
        // The setup's own failure is the run's: one in the removal after it is only printed.
        await IosHost.remove(name, made).catch((removal: unknown) =>
          process.stderr.write(`ios ${name} ${made}: removal failed: ${String(removal)}\n`),
        );
        throw error;
      }
    });
    return new IosHost(name, udid, bundle, user, drill, provider);
  }

  get signedUp(): SignedUp | undefined {
    return this.stage.kind === "signedUp"
      ? { at: this.stage.at, passkeyMs: this.stage.passkeyMs }
      : undefined;
  }

  static stamped(raw: string): Line | undefined {
    try {
      const event = JSON.parse(raw);
      const at = logged(event?.timestamp ?? "");
      if (typeof event?.eventMessage !== "string" || at === undefined) return undefined;
      return { at, message: event.eventMessage };
    } catch {
      return undefined;
    }
  }

  async launch(steps: string[]): Promise<void> {
    const cancel = new AbortController();
    const answered =
      this.stage.kind === "unlaunched"
        ? this.provider.answer(this.udid, this.bundle, cancel.signal)
        : undefined;
    // Its failure is read where it is awaited below; until then a rejection must not end the run.
    answered?.catch(() => undefined);
    if (this.stage.kind === "unlaunched") this.stage = { kind: "launched" };
    try {
      await simctl(
        "launch",
        "--terminate-running-process",
        this.udid,
        this.bundle,
        ...this.drill(this.user, steps),
      );
    } catch (error) {
      // No sheet comes from a launch that failed: its answer ends once its test has closed.
      cancel.abort();
      await answered?.catch(() => undefined);
      throw error;
    }
    if (answered === undefined) return;
    // The sheet shows once the app runs: its span starts where the launch's ends.
    const launched = Date.now();
    process.stderr.write(`ios ${this.name} ${this.udid}: sign-up sheet\n`);
    // The sign-up ends as the provider completes it, not as the test that answered it closes,
    // which the app's next steps never wait on.
    const at = await answered;
    process.stderr.write(`ios ${this.name} ${this.udid}: signed up\n`);
    this.stage = { kind: "signedUp", at, passkeyMs: at - launched };
  }

  /** Ends the simulator and deletes it, after every setup, UI test and teardown queued before. */
  close(): Promise<void> {
    this.stream.kill();
    return this.provider.alone(() => IosHost.remove(this.name, this.udid));
  }

  private static async remove(name: string, udid: string): Promise<void> {
    process.stderr.write(`ios ${name} ${udid}: shutdown\n`);
    await simctl("shutdown", udid).catch(() => "");
    process.stderr.write(`ios ${name} ${udid}: delete\n`);
    await simctl("delete", udid);
    process.stderr.write(`ios ${name} ${udid}: deleted\n`);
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
  /** The run user's passkey file, which every device of the user signs in with. */
  private readonly passkey: string;

  constructor(
    name: string,
    application: string,
    store: string,
    url: string,
    user: string,
    passkey: string,
  ) {
    this.name = name;
    this.application = application;
    this.store = store;
    this.url = url;
    this.user = user;
    this.passkey = passkey;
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
        this.passkey,
        RP_ORIGIN,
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

/**
 * The loopback hop in front of the deployment every device dials: open, or cut for all at once. It
 * passes each request and WebSocket upgrade on to the deployment under the deployment's own host
 * name, over TLS where the deployment is HTTPS, so one hop stands in front of a local backend or
 * the orb's meeting point (`p2p/meet.ts`), whose routes it answers itself where it is that point.
 */
class Hop {
  private readonly live = new Set<Socket>();
  private cut = false;
  /** The deployment's bytes to the device, kept in order while the hop holds them. */
  private held: Array<() => void> | undefined;
  private readonly server: HttpServer;

  private constructor(
    target: URL,
    route: (request: IncomingMessage, response: ServerResponse) => boolean,
  ) {
    const secure = target.protocol === "https:";
    const port = Number(target.port || (secure ? 443 : 80));
    const keep = (socket: Socket) => {
      this.live.add(socket);
      socket.on("close", () => this.live.delete(socket));
      socket.on("error", () => undefined);
    };
    this.server = createHttpServer((request, response) => {
      if (route(request, response)) return;
      const outbound = (secure ? httpsRequest : httpRequest)(
        {
          host: target.hostname,
          port,
          method: request.method,
          path: request.url,
          headers: { ...request.headers, host: target.host },
          agent: false,
        },
        (answer) => {
          response.writeHead(answer.statusCode ?? 502, answer.headers);
          answer.pipe(response);
        },
      );
      outbound.on("socket", keep);
      outbound.on("error", () => response.destroy());
      request.pipe(outbound);
    });
    this.server.on("connection", (socket: Socket) => {
      if (this.cut) return socket.destroy();
      keep(socket);
    });
    this.server.on("upgrade", (request: IncomingMessage, inbound: Socket, head: Buffer) => {
      const outbound = secure
        ? tlsConnect({ host: target.hostname, port, servername: target.hostname })
        : connect(port, target.hostname);
      keep(outbound);
      inbound.on("close", () => outbound.destroy());
      outbound.on("close", () => inbound.destroy());
      const headers = request.rawHeaders.flatMap((value, at, all) =>
        at % 2 === 1
          ? []
          : [`${value}: ${value.toLowerCase() === "host" ? target.host : (all[at + 1] ?? "")}`],
      );
      outbound.write(
        `${request.method ?? "GET"} ${request.url ?? "/"} HTTP/1.1\r\n${headers.join("\r\n")}\r\n\r\n`,
      );
      outbound.write(head);
      inbound.pipe(outbound);
      outbound.on("data", (chunk: Buffer) => {
        if (this.held === undefined) inbound.write(chunk);
        else this.held.push(() => inbound.write(chunk));
      });
    });
  }

  static async open(
    target: string,
    port: number,
    route: (request: IncomingMessage, response: ServerResponse) => boolean = () => false,
  ): Promise<Hop> {
    const hop = new Hop(new URL(target), route);
    await new Promise<void>((listening) => hop.server.listen(port, "127.0.0.1", listening));
    return hop;
  }

  /** Whether the deployment's answers wait at the hop, the device's own bytes still passing: a
   * release hands on every one kept, in order. */
  hold(held: boolean): void {
    if (held) {
      this.held ??= [];
      return;
    }
    const kept = this.held ?? [];
    this.held = undefined;
    for (const write of kept) write();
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
    /** `2`: the two devices are two users, `b` joining `a`'s space by an invite. */
    users: { type: "string" },
    logs: { type: "boolean", default: false },
    /** `<port>,<url>`: run the run here as the meeting point at that port, reached at that URL. */
    meet: { type: "string" },
    /** `<port>,<url>`: the relay binds that port, its clients dial it at that URL. */
    relay: { type: "string" },
    /** `<url>`: run this machine's one device for the meeting point at that URL. */
    agent: { type: "string" },
    side: { type: "string", default: "a" },
    /** `b` holds `a`'s page to its sealed end with no stand; the run passes only while no answer
     * that page is handed offline is empty (docs/spec/queries/watches.yaml, Holds). */
    unstood: { type: "boolean", default: false },
    /** `a`, its own socket cut, writes a page and its block, so its frames name the page by its
     * minted id; `b` holds them, `a` reconnects, and the run passes only once `b` reads the block
     * through the page's id online and again with its own socket cut (docs/spec/storage/ids.md,
     * First; docs/spec/sync/pages.yaml, Echo). */
    minted: { type: "boolean", default: false },
    /** Once linked, `a` types its block to the text it holds, and `b` holds that frame before both
     * go offline: a placed patch never takes a row `b` showed out of its reads
     * (docs/spec/sync/peers.yaml, Placed; Principle 4). */
    nudged: { type: "boolean", default: false },
    /** Once linked, `b` closes its session and opens another, and the run passes only once that
     * session links again and both ways cross (docs/spec/sync/peers.yaml, Gated; Principle 3). */
    reshared: { type: "boolean", default: false },
    /** `b` closes its session; `a` writes a page and its block while its hop holds the deployment's
     * answers, so `a` still holds their bodied frames; `b` opens that page online, asks a second
     * page while its own hop holds that answer, links again and holds `a`'s frames before the
     * second page answers; its socket is then cut, and the run passes only while the first page
     * still shows its block (docs/spec/sync/peers.yaml, Placed; docs/spec/storage/ids.md, First;
     * Principle 4). */
    between: { type: "boolean", default: false },
    /** Once linked, with `b`'s page held and answered online, `a` writes `insert` (a block, which
     * patches the page's order row `a` minted and `b` holds under its hosted id), `patch` (the page
     * row) or `both` on its page; `b` holds the frames online, its socket is cut, and the run
     * passes only while its answers then still show them (docs/spec/sync/peers.yaml, Placed;
     * docs/spec/storage/ids.md, First; Principle 4). */
    landed: { type: "string" },
  },
});
/** What a host is handed: what the run built once, and where it keeps scratch files. */
interface Built extends Signer {
  app: () => Promise<string>;
  application: () => Promise<string>;
  scratch: string;
  /** The passkey provider every simulator signs up through, set up once a run. */
  provider: () => Promise<Provider>;
}

/**
 * A kind `--pair` names: the port of the hop its device `a` or `b` dials, which a mobile build
 * bakes, and how that device opens for `user` with the hop's URL. The run opens one hop a port and
 * cuts them all at once.
 */
interface Kind {
  port: (name: "a" | "b") => number;
  /** The mobile library its app links, which `tools/build.ts mobile <platform>` writes. */
  mobile?: "ios" | "android";
  open: (name: "a" | "b", user: string, hop: string, built: Built) => Promise<Host>;
}

const HOSTS: Record<string, Kind> = {
  // Both simulators run one build, so both dial the port it baked.
  ios: {
    port: () => IOS_HOP,
    mobile: "ios",
    open: async (name, user, _hop, built) =>
      IosHost.open(name, await built.app(), user, await built.provider()),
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
        join(PASSKEYS, `${user}.json`),
      ),
  },
  "rn-ios": {
    port: () => 47031,
    mobile: "ios",
    open: async (name, user, hop, built) =>
      IosHost.open(
        name,
        await built.builds.ios(hop, RP_ID),
        user,
        await built.provider(),
        reactNative,
      ),
  },
  kotlin: {
    port: (name) => (name === "a" ? 47041 : 47042),
    mobile: "android",
    open: async (name, user, hop, built) =>
      AndroidHost.open(name, await built.builds.kotlin(name, hop), user, kotlinDrill, built),
  },
  "rn-android": {
    port: (name) => (name === "a" ? 47032 : 47033),
    mobile: "android",
    open: async (name, user, hop, built) =>
      AndroidHost.open(name, await built.builds.android(name, hop), user, nativeDrill, built),
  },
};

const pair = values.pair.split(",");
if (
  pair.length !== (values.agent === undefined ? 2 : 1) ||
  pair.some((kind) => HOSTS[kind] === undefined)
)
  throw new Error(
    `--pair takes two of ${Object.keys(HOSTS).join(", ")}, such as ios,node; with --agent, one`,
  );
/**
 * Refuses a mobile library built from another wire contract than this checkout's before anything
 * boots: the app would fail only at sign-in (docs/spec/sync/contracts.yaml, Admit).
 */
const wire = /CURRENT_WIRE_CONTRACT_ID: &str =\s*"([^"]+)"/.exec(
  readFileSync(join(ROOT, "crates/storage/src/contract.rs"), "utf8"),
)?.[1];
if (wire === undefined) throw new Error("crates/storage/src/contract.rs names no wire contract");
const NATIVE = join(ROOT, "packages/platforms/react-native/native");
const local = values.meet === undefined ? pair : [];
for (const platform of new Set(local.flatMap((kind) => HOSTS[kind]?.mobile ?? []))) {
  const directory =
    platform === "ios" ? join(NATIVE, "apple/ConvexEmbedded.xcframework") : join(NATIVE, "android");
  const libraries = existsSync(directory)
    ? readdirSync(directory, { recursive: true, encoding: "utf8" }).filter((file) =>
        /libconvex_embedded_host\.(a|so)$/.test(file),
      )
    : [];
  const stale = libraries.filter(
    (file) => !readFileSync(join(directory, file)).includes(Buffer.from(wire)),
  );
  if (libraries.length === 0 || stale.length > 0)
    throw new Error(
      `the ${platform} mobile library ${libraries.length === 0 ? "is not built" : `speaks another wire than ${wire} (${stale.join(", ")})`}: run node tools/build.ts mobile ${platform}`,
    );
}

const [runs, writes, gap] = [values.runs, values.writes, values.gap].map(Number);
const hopUrl = (port: number) => `http://127.0.0.1:${port}`;
mkdirSync(TARGET, { recursive: true });
mkdirSync(PASSKEYS, { recursive: true });
const scratch = mkdtempSync(join(tmpdir(), "p2p-"));
const keyFile = join(scratch, "pack.pem");
writeFileSync(keyFile, signingKey);

/**
 * The notes app's Bench configuration for the simulator, built to dial the hop: Release's code
 * plus the drill, so the run measures what ships. The build fails a stale `.env.local`.
 */
const iosApp = async (): Promise<string> => {
  const derived = join(TARGET, "ios");
  await exec(
    "xcodebuild",
    [
      "-project",
      "demos/notes/swift/Notes.xcodeproj",
      "-scheme",
      "Embedded",
      "-sdk",
      "iphonesimulator",
      "-arch",
      "arm64",
      "-configuration",
      "Bench",
      "-derivedDataPath",
      derived,
      "-quiet",
      "build",
      `VITE_CONVEX_URL=${hopUrl(IOS_HOP)}`,
      `CONVEX_EMBEDDED_SIGNING_KEY_FILE=${keyFile}`,
      `EMBEDDED_RP_ID=${RP_ID}`,
      "EMBEDDED_RP_MODE=?mode=developer",
    ],
    {
      env: {
        VITE_CONVEX_URL: hopUrl(IOS_HOP),
        VITE_CONVEX_SITE_URL: "",
        CONVEX_EMBEDDED_SIGNING_KEY_FILE: keyFile,
      },
    },
  );
  const app = join(derived, "Build/Products/Bench-iphonesimulator/Embedded.app");
  const baked = readFileSync(join(app, "deployment.txt"), "utf8");
  if (baked !== hopUrl(IOS_HOP))
    throw new Error(
      `the app dials ${baked}, not the hop ${hopUrl(IOS_HOP)}: the repository's .env.local names it`,
    );
  return app;
};

/** The demo's generated module with its device-only modules by absolute URL. */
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
      `export const localModules = ${JSON.stringify(Object.fromEntries(["attachments", "pins", "recent"].map((n) => [`local/${n}`, local(n)])))};`,
    ].join("\n"),
  );
  return module;
};

/**
 * The bench's stock relay, which the devices dial at its own URL: protocol v3 signs the URL a
 * device dialed (docs/spec/sync/peers.yaml, Dialed), so no hop can stand in front of it. What it
 * carried is read off its process by `nettop`, macOS's per-process socket counts, or on Linux off
 * its process's read and write counts, which a relay spends on its sockets alone.
 */
const relayed = async (
  public_: string[] = [],
): Promise<{
  url: string;
  carried: () => Promise<number>;
  end: () => void;
}> => {
  const binary = join(ROOT, "target/trace/bench-peer");
  if (!existsSync(binary)) await exec("cargo", ["build", "-p", "bench-peer", "--profile", "trace"]);
  const relay = spawn(binary, ["endpoint", "relay", ...public_], {
    stdio: ["pipe", "pipe", "inherit"],
  });
  const line = await new Promise<string>((resolve, reject) => {
    relay.once("exit", (code) => reject(new Error(`the relay exited ${String(code)}`)));
    createInterface({ input: relay.stdout ?? process.stdin }).once("line", resolve);
  });
  const [ready, url] = line.split(" ");
  if (ready !== "ready" || url === undefined) throw new Error(`the relay said ${line}`);
  const carried = async (): Promise<number> => {
    if (process.platform === "linux") {
      // The relay's TCP sockets' own counts: a socket's bytes pass no read or write the process's
      // `/proc/<pid>/io` counts.
      const port = public_[0] ?? new URL(url).port;
      const sockets = await exec("ss", ["-tinH", `( sport = :${port} )`]);
      return [...sockets.matchAll(/bytes_(?:sent|received):(\d+)/g)].reduce(
        (sum, match) => sum + Number(match[1]),
        0,
      );
    }
    const csv = await exec("nettop", ["-P", "-L", "1", "-x", "-n"]);
    const row =
      csv
        .split("\n")
        .find((line) => line.split(",")[1]?.endsWith(`.${String(relay.pid)}`))
        ?.split(",") ?? [];
    return Number(row[4] ?? 0) + Number(row[5] ?? 0);
  };
  return { url, carried, end: () => relay.stdin?.end("\n") };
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

/**
 * Closes every one of `hosts`, one failing never leaving another open, within the phase guard; the
 * first failure is thrown once all have ended.
 */
const closed = async (what: string, hosts: Host[]): Promise<void> => {
  const ended = await within(what, Promise.allSettled(hosts.map((host) => host.close())));
  const failure = ended.find((one) => one.status === "rejected");
  if (failure !== undefined) throw failure.reason;
};

/** The step's `done` line, or a throw at once when the host logs that it could not sign in. */
/**
 * The `roles` stage: `a`, the space's owner, makes `b` an owner, then `b` makes `a` an editor;
 * each step ends once both devices' held member lists show it, and both lists then name every
 * member and role alike. Answers `true`, or the two lists where they part.
 */
const reroled = async (
  a: Host,
  b: Host,
  named: { a: string; b: string },
): Promise<true | Record<string, unknown>> => {
  const roles = async (host: Host, step: string): Promise<string> => {
    const since = host.lines.all.length;
    await host.launch([step]);
    await done(host, step, since);
    return (
      host.lines.all.slice(since).find((line) => line.message.startsWith("drill roles "))
        ?.message ?? ""
    ).slice("drill roles ".length);
  };
  const role = async (host: Host, step: string): Promise<string> => {
    const since = host.lines.all.length;
    await host.launch([step, "idle"]);
    await done(host, "idle", since);
    return (
      host.lines.all.slice(since).find((line) => line.message.startsWith("drill role "))?.message ??
      ""
    );
  };
  const shown: Record<string, unknown> = {};
  const listed = (roles: Record<string, string>): string =>
    JSON.stringify(
      Object.entries(roles)
        .map(([name, role]) => `${name}:${role}`)
        .sort(),
    );
  try {
    // Each device's own member row, which it minted, under the name the deployment holds for it.
    const lists = await Promise.all([
      roles(a, `roles:${SPACE}|${named.a}|owner`),
      roles(b, `roles:${SPACE}|${named.b}|editor`),
    ]);
    shown.named = lists;
    const before = listed({ [named.a]: "owner", [named.b]: "editor" });
    if (lists.some((list) => list !== before)) return shown;
    shown.promote = await role(a, `role:${SPACE}|${named.b}|owner`);
    shown.promoted = await Promise.all([
      roles(a, `roles:${SPACE}|${named.b}|owner`),
      roles(b, `roles:${SPACE}|${named.b}|owner`),
    ]);
    shown.demote = await role(b, `role:${SPACE}|${named.a}|editor`);
    const demoted = await Promise.all([
      roles(a, `roles:${SPACE}|${named.a}|editor`),
      roles(b, `roles:${SPACE}|${named.a}|editor`),
    ]);
    shown.demoted = demoted;
    const after = listed({ [named.a]: "editor", [named.b]: "owner" });
    return demoted.every((list) => list === after) ? true : shown;
  } catch (error) {
    shown.error = error instanceof Error ? error.message : String(error);
    return shown;
  }
};

const done = (host: Host, step: string, since: number): Promise<Line> =>
  within(
    `${host.name}: ${step}`,
    Promise.race([
      host.lines.next((line) => line.message === `drill ${step} done`, since),
      host.lines
        .next((line) => line.message.startsWith("drill signin "), 0)
        .then((line) => Promise.reject(new Error(`${host.name}: ${line.message}`))),
    ]),
  );

/**
 * Per write `i` of `from`, the milliseconds until `to` first showed `i` letters of it, and when:
 * signed, so a span below zero shows the clocks' residual skew instead of hiding it.
 */
const latencies = (from: Host, to: Host, since: number): Array<{ ms: number; at: number }> => {
  const wrote = from.lines.all.slice(since).flatMap((line) => {
    const match = /^drill wrote (\d+)$/.exec(line.message);
    return match === null ? [] : [{ i: Number(match[1]), at: line.at }];
  });
  const saw = to.lines.all.slice(since).flatMap((line) => {
    const match = /^drill saw (\d+)$/.exec(line.message);
    return match === null ? [] : [{ n: Number(match[1]), at: line.at }];
  });
  return wrote.flatMap(({ i, at }) => {
    const seen = saw.find(({ n }) => n === i);
    return seen === undefined ? [] : [{ ms: seen.at - at, at: seen.at }];
  });
};

const percentile = (values: number[], p: number): number | null => {
  const sorted = [...values].sort((a, b) => a - b);
  return sorted.length === 0
    ? null
    : (sorted[Math.min(sorted.length - 1, Math.floor(p * sorted.length))] ?? null);
};

/** What a failed run reports of each device: its steps, dumps and failures, never its peers lines. */
const tails = (a: Host, b: Host): Record<string, string[]> =>
  Object.fromEntries(
    [a, b].map((host) => [
      host.name,
      host.lines.all
        .map((line) => line.message.slice(0, 300))
        .filter((message) => /^(drill (?!peers|session)|dump )/.test(message))
        .slice(-24),
    ]),
  );

/** The letters each page's first block holds, as a device's `dump` line lists them. */
const dumped = (host: Host, since: number): Record<string, number> => {
  const line = host.lines.all
    .slice(since)
    .findLast((one) => one.message.startsWith(`dump ${SPACE}: `));
  const pages: Record<string, number> = {};
  for (const page of (line?.message.slice(`dump ${SPACE}: `.length) ?? "").split(" || ")) {
    const [title = "", texts = ""] = page.split(/ =>(?: |$)/);
    pages[title] = (texts.split(" / ")[0] ?? "").replace(/[^a-z]/g, "").length;
  }
  return pages;
};

/**
 * Deploys the notes demo to `backend` from a project of its own, as `run.ts` deploys the bench's,
 * so the CLI writes no `.env.local` into the checkout.
 */
/** The Convex project the run deploys from, kept until the run ends for later `env set`s. */
const PROJECT = join(ROOT, "packages/embedded/node_modules/.cache", `p2p-app-${process.pid}`);

/**
 * Pushes the demo and its environment, answering how to add an origin to `RP_ORIGINS`: an
 * Android app's ceremonies come from `android:apk-key-hash:<its signing certificate>`, known once
 * it is built.
 */
const deploy = async (
  backend: Backend,
  relays: string,
): Promise<(origin: string) => Promise<void>> => {
  const project = PROJECT;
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
  await exec(CONVEX, ["env", "set", "RP_ID", RP_ID], options);
  await exec(CONVEX, ["env", "set", "RP_ORIGINS", RP_ORIGIN], options);
  // The team the notes project signs with (`DEVELOPMENT_TEAM`), which a simulator build's
  // application identifier carries too.
  await exec(CONVEX, ["env", "set", "APPLE_TEAM_ID", "U829M9DC6Z"], options);
  const origins = new Set([RP_ORIGIN]);
  let set: Promise<unknown> = Promise.resolve();
  return (origin) => {
    if (origins.has(origin)) return set.then(() => undefined);
    origins.add(origin);
    const listed = [...origins].join(",");
    set = set.then(() => exec(CONVEX, ["env", "set", "RP_ORIGINS", listed], options));
    return set.then(() => undefined);
  };
};

/** The passkey provider, set up the first time a simulator needs it, from the deployment at `site`. */
let provider: Promise<Provider> | undefined;
const providing = (site: string) => () => (provider ??= Provider.open(TARGET, RP_ID, site));
const unprovide = () =>
  provider?.then(
    (one) => one.close(),
    () => undefined,
  );

if (values.agent !== undefined) {
  const side = values.side === "b" ? "b" : "a";
  const kind = HOSTS[pair[0] ?? ""];
  if (kind === undefined) throw new Error("--agent runs one kind");
  const hop = await Hop.open(values.agent, kind.port(side));
  const built: Built = {
    app: iosApp,
    application: nodeApplication,
    scratch,
    builds: new Builds(keyFile, join(TARGET, "mobile")),
    provider: providing(`${values.agent}/http`),
    allow: async (origin) => {
      throw new Error(
        `an agent's deployment is the meeting point's: add ${origin} to its RP_ORIGINS there`,
      );
    },
    relay: "",
  };
  await new Agent(values.agent, side, {
    open: (user) => kind.open(side, user, hopUrl(kind.port(side)), built),
    cut: (closed) => hop.close(closed),
  }).run(pair[0] ?? "");
  hop.end();
  await unprovide();
  process.exit(0);
}

const relay = await relayed(values.relay?.split(","));
// A first fetch of the backend pushes an anonymous deployment from a project of its own, which
// writes its `.env.local` there: the repository's is the one every mobile build bakes its URL from.
const fetching = join(ROOT, "packages/embedded/node_modules/.cache", `p2p-fetch-${process.pid}`);
mkdirSync(fetching, { recursive: true });
writeFileSync(
  join(fetching, "package.json"),
  JSON.stringify({ private: true, dependencies: { convex: "*" } }),
);
const backend = await Backend.open(`p2p-${process.pid}`, CONVEX, fetching).finally(() =>
  rmSync(fetching, { recursive: true, force: true }),
);
const meet = values.meet === undefined ? undefined : new Meet();
const ports = [
  ...new Set(pair.flatMap((kind) => [HOSTS[kind]?.port("a"), HOSTS[kind]?.port("b")])),
].filter((port) => port !== undefined && meet === undefined);
const hops = await Promise.all(ports.map((port) => Hop.open(backend.url, port)));
if (meet !== undefined)
  hops.push(
    await Hop.open(backend.url, Number(values.meet?.split(",")[0]), (request, response) =>
      meet.route(request, response),
    ),
  );
/** `side`'s own hop holding the deployment's answers to it, or handing them on. */
const hold = (held: boolean, side: "a" | "b"): void => {
  const at = ports.indexOf(HOSTS[pair[side === "a" ? 0 : 1] ?? ""]?.port(side));
  if (at < 0 || ports.length < 2) throw new Error(`no hop of ${side}'s own to hold`);
  hops[at]?.hold(held);
};
const cut = async (closed: boolean, side?: "a" | "b"): Promise<void> => {
  if (meet !== undefined) return meet.cut(closed);
  if (side !== undefined) {
    const at = ports.indexOf(HOSTS[pair[side === "a" ? 0 : 1] ?? ""]?.port(side));
    if (at < 0 || ports.length < 2) throw new Error(`no hop of ${side}'s own to cut`);
    return hops[at]?.close(closed);
  }
  for (const hop of hops) hop.close(closed);
};
try {
  const allow = await deploy(backend, relay.url);
  const once = (make: () => Promise<string>): (() => Promise<string>) => {
    let made: Promise<string> | undefined;
    return () => (made ??= make());
  };
  const built: Built = {
    app: once(iosApp),
    application: once(nodeApplication),
    scratch,
    builds: new Builds(keyFile, join(TARGET, "mobile")),
    provider: providing(`${backend.url}/http`),
    allow,
    relay: relay.url,
    backend: backend.url,
  };
  if (local.includes("ios")) await built.app();
  if (local.includes("node")) await built.application();
  if (meet !== undefined) {
    const kinds = await meet.kinds();
    if (kinds.join(",") !== pair.join(","))
      throw new Error(`the agents run ${kinds.join(",")}, not --pair ${pair.join(",")}`);
  }
  const report = join(ROOT, "target/bench/p2p.jsonl");
  mkdirSync(join(ROOT, "target/bench"), { recursive: true });
  const invited = values.users === "2" || HOSTS[pair[1] ?? ""]?.mobile === "ios";
  for (let at = 1; at <= runs; at++) {
    const user = `p2p${at}${randomBytes(3).toString("hex")}`;
    // Both opens end before the run goes on or fails: a host still booting when the provider, the
    // hops and the deployment close would be left behind, and the host that opened is closed.
    const opened = await Promise.allSettled(
      (["a", "b"] as const).map(async (name, index): Promise<Host> => {
        const named = invited ? `${user}${name}` : user;
        if (meet !== undefined) return meet.open(name, named);
        const kind = HOSTS[pair[index] ?? ""];
        if (kind === undefined) throw new Error(`no host kind ${pair[index] ?? ""}`);
        return kind.open(name, named, hopUrl(kind.port(name)), built);
      }),
    );
    const failed = opened.find((one) => one.status === "rejected");
    const hosts = opened.flatMap((one) => (one.status === "fulfilled" ? [one.value] : []));
    if (failed !== undefined) {
      // The open's failure is the run's: one closing the host that opened is only printed.
      await closed(`run ${String(at)}'s teardown`, hosts).catch((error: unknown) =>
        process.stderr.write(`p2p run ${String(at)}'s teardown failed: ${String(error)}\n`),
      );
      throw failed.reason;
    }
    const [a, b] = hosts;
    if (a === undefined || b === undefined) throw new Error("two hosts");
    const result: Record<string, unknown> = {
      run: at,
      pair: pair.join(","),
      users: invited ? 2 : 1,
      writes,
      gap,
    };
    // The spans the harness spends around what a run measures: a relaunch, the passkey sheet, the
    // reconnect clock's wait for the deployment, each apart from the link, join and restore.
    const harness: Record<string, number> = {};
    result.harness = harness;
    await cut(false);
    try {
      const mine = { a: "A notes", b: "B notes" };
      const seed = [
        `made:shared|${SPACE}`,
        `page:${SPACE}|${mine.a}|-`,
        `page:${SPACE}|${mine.b}|-`,
        "idle",
      ];
      const said = async (host: Host, verb: string, since: number): Promise<string> =>
        (
          await within(
            `${host.name}: ${verb}`,
            host.lines.next((line) => line.message.startsWith(`drill ${verb} `), since),
          )
        ).message.slice(`drill ${verb} `.length);
      let request = "";
      if (invited) {
        // The invite's rows reach the deployment before `b` opens it: `a` idle after minting.
        await a.launch([...seed, `invite:${SPACE}`, "idle"]);
        const text = await said(a, "invite", 0);
        await done(
          a,
          "idle",
          a.lines.all.findIndex((line) => line.message.startsWith("drill invite ")),
        );
        const joined = Date.now();
        await b.launch([`accept:${text}`]);
        // The launch spans the simulator's launch and the passkey sheet a UI test answers, up to
        // the sign-up the provider completed; the join is what the app spends after it to accept.
        const launched = b.signedUp?.at ?? Date.now();
        const accepted = await done(b, `accept:${text}`, 0);
        result.accept = await said(b, "accept", 0);
        harness.launchMs = launched - joined - (b.signedUp?.passkeyMs ?? 0);
        if (b.signedUp !== undefined) harness.passkeyMs = b.signedUp.passkeyMs;
        result.joinMs = accepted.at - launched;
      } else {
        await a.launch([...seed, "request"]);
        await done(a, "request", 0);
        await b.launch(["request"]);
        request = await said(b, "request", 0);
        result.requested = request !== "none";
      }
      const marks = { a: a.lines.all.length, b: b.lines.all.length };
      const exchange = (own: string, theirs: string) =>
        `exchange:${own}|${theirs}|${writes}|${gap}`;
      // docs/spec/sync/peers.yaml, Scope: a session's links count the user's own devices, so two
      // users wait for the shared room to seat the other.
      const link = invited ? "roomed" : "linked";
      // The exchange rides the launch that opened the pages and waits at `offline` for the cut, so no
      // host relaunches while a run counts: a relaunch would drop the held reads and count a cold
      // start in its first edit.
      const unstood = (side: "a" | "b", after: boolean) =>
        !values.unstood || side === "a" ? [] : after ? ["unstood-check"] : [`unstood:${mine.a}`];
      const shows = (theirs: string) => `shows:${theirs}|${wrote.rows}|${wrote.icon}`;
      const wrote = {
        rows: values.landed === "patch" ? 1 : 2,
        icon: values.landed === "insert" ? "-" : "pin",
        frames: values.landed === "both" ? 2 : 1,
      };
      const tail = (own: string, theirs: string, side: "a" | "b") => [
        `open:${own}`,
        `open:${theirs}`,
        "idle",
        link,
        ...unstood(side, false),
        ...(!values.nudged ? [] : side === "a" ? [`retype:${own}`] : ["heard:1"]),
        ...(!values.reshared || side === "a" ? [] : ["reshare", "relinked"]),
        ...(!values.between
          ? []
          : side === "a"
            ? [
                "parted",
                `page:${SPACE}|${BETWEEN}|-`,
                `page:${SPACE}|${SECOND}|-`,
                `open:${BETWEEN}`,
                "idle",
                "told:go",
                `write:insert|${BETWEEN}`,
              ]
            : [
                "part",
                "told:go",
                `open:${BETWEEN}`,
                `shows:${BETWEEN}|2|-`,
                "told:hold",
                `ask:${SECOND}`,
                "share",
                "relinked",
                "caught",
                "told:release",
                `asked:${SECOND}`,
                "offline",
                `shows:${BETWEEN}|2|-`,
                "online",
              ]),
        ...(values.landed === undefined
          ? []
          : side === "a"
            ? ["told:go", `write:${values.landed}|${own}`]
            : [`heard:${wrote.frames}`, "offline", shows(theirs), "online"]),
        ...(!values.minted
          ? []
          : side === "a"
            ? ["offline", `page:${SPACE}|${MINTED}|-`, "online", "idle"]
            : ["heard:2", `titled:${MINTED}`, "offline", `titled:${MINTED}`, "online"]),
        "offline",
        exchange(own, theirs),
        ...unstood(side, true),
        "online",
        "idle",
      ];
      if (invited) {
        await Promise.all([
          a.launch(tail(mine.a, mine.b, "a")),
          b.launch(tail(mine.b, mine.a, "b")),
        ]);
      } else {
        await a.launch([`unlock:${request}`, ...tail(mine.a, mine.b, "a")]);
        result.unlock = await said(a, "unlock", marks.a);
        const approved = Date.now();
        await b.launch(["unlocked", ...tail(mine.b, mine.a, "b")]);
        await done(b, "unlocked", marks.b);
        result.approveMs = Date.now() - approved;
      }
      const linkedAt = Date.now();
      const idled = await Promise.all([done(a, "idle", marks.a), done(b, "idle", marks.b)]);
      const roomed = await Promise.all([done(a, link, marks.a), done(b, link, marks.b)]);
      if (values.unstood) await done(b, `unstood:${mine.a}`, marks.b);
      if (values.nudged) await done(b, "heard:1", marks.b);
      if (values.reshared) await done(b, "relinked", marks.b);
      if (values.between) {
        // `a`'s push of the page commits while its answer waits at the hop, so its frames stay
        // bodied; `b` lands the page online, then holds those frames while its second page's
        // answer waits at its own hop.
        await done(a, `open:${BETWEEN}`, marks.a);
        const opened = a.lines.all.findIndex(
          (line, at) => at >= marks.a && line.message.startsWith(`drill open:${BETWEEN} `),
        );
        await done(a, "idle", opened);
        hold(true, "a");
        await a.launch(["!go"]);
        await b.launch(["!go"]);
        await done(b, `shows:${BETWEEN}|2|-`, marks.b);
        hold(true, "b");
        await b.launch(["!hold"]);
        await done(b, "caught", marks.b);
        hold(false, "b");
        await b.launch(["!release"]);
        await done(b, `asked:${SECOND}`, marks.b);
        await cut(true, "b");
        await done(b, "offline", marks.b);
        const told = Date.now();
        const [shown] = await Promise.allSettled([
          done(b, `shows:${BETWEEN}|2|-`, b.lines.all.length),
        ]);
        const held = b.lines.all.length;
        hold(false, "a");
        await cut(false, "b");
        await done(b, "online", held);
        result.between =
          shown.status === "fulfilled" ? { ms: shown.value.at - told } : { stalled: true };
        marks.a = a.lines.all.length;
        marks.b = b.lines.all.length;
      }
      if (values.landed !== undefined) {
        // `b` holds `a`'s frames online over the page it answered, then loses its own socket.
        await a.launch(["!go"]);
        await done(b, `heard:${wrote.frames}`, marks.b);
        await cut(true, "b");
        await done(b, "offline", marks.b);
        const told = Date.now();
        const [shown] = await Promise.allSettled([done(b, shows(mine.a), b.lines.all.length)]);
        const held = b.lines.all.length;
        await cut(false, "b");
        await done(b, "online", held);
        result.placed = {
          kind: values.landed,
          shown: shown.status === "fulfilled",
          ms: shown.status === "fulfilled" ? shown.value.at - told : undefined,
        };
        marks.b = b.lines.all.length;
      }
      if (values.minted) {
        await cut(true, "a");
        await Promise.all([
          done(a, `page:${SPACE}|${MINTED}|-`, marks.a),
          done(b, "heard:2", marks.b),
        ]);
        const written = a.lines.all.length;
        await cut(false, "a");
        const reopened = Date.now();
        const online = await Promise.allSettled([
          done(a, "idle", written),
          done(b, `titled:${MINTED}`, marks.b),
        ]);
        const shown = b.lines.all.length;
        await cut(true, "b");
        const offline = await Promise.allSettled([done(b, `titled:${MINTED}`, shown)]);
        await cut(false, "b");
        await done(b, "online", shown);
        result.minted = {
          online: online[1].status === "fulfilled" ? online[1].value.at - reopened : "stalled",
          offline: offline[0].status === "fulfilled" ? "read" : "stalled",
        };
        marks.a = a.lines.all.length;
        marks.b = b.lines.all.length;
      }
      // The link from both hosts idle on their open pages to both seated: never the relaunch and
      // page opens before it, which `harness.relaunchMs` counts.
      const ready = Math.max(...idled.map((line) => line.at));
      harness.relaunchMs = ready - linkedAt;
      result.linkMs = Math.max(...roomed.map((line) => line.at)) - ready;
      await Promise.all([a.clock?.(), b.clock?.()]);
      const before = await relay.carried();
      await cut(true);
      await backend.stop();
      result.deploymentStopped = true;
      await Promise.all([done(a, "offline", marks.a), done(b, "offline", marks.b)]);
      const cutAt = Date.now();
      const steps = { a: exchange(mine.a, mine.b), b: exchange(mine.b, mine.a) };
      // A write still unshown when the guard ends is waited for after the return, so a run tells
      // one delayed until the deployment carries it from one lost (Principle 5).
      const ended = await Promise.allSettled([
        done(a, steps.a, marks.a),
        done(b, steps.b, marks.b),
      ]);
      const stalled = ended.flatMap((one) =>
        one.status === "rejected" ? [String(one.reason)] : [],
      );
      if (stalled.length > 0) result.stalled = stalled;
      const exchangeMs = Date.now() - cutAt;
      result.exchangeMs = exchangeMs;
      const exchangeEnd = await relay.carried();
      const relayBytes = exchangeEnd - before;
      result.relayBytes = relayBytes;
      const ab = latencies(a, b, 0).map((one) => one.ms);
      const ba = latencies(b, a, 0).map((one) => one.ms);
      result.aToB = {
        crossed: ab.length,
        p50: percentile(ab, 0.5),
        p99: percentile(ab, 0.99),
        max: percentile(ab, 1),
        ms: ab,
      };
      result.bToA = {
        crossed: ba.length,
        p50: percentile(ba, 0.5),
        p99: percentile(ba, 0.99),
        max: percentile(ba, 1),
        ms: ba,
      };
      // The relay's traffic still cut and linked with nothing written, over as long as the exchange
      // took: the keepalives and probes the exchange's count also holds. A relayed write is at
      // least one datagram of the writer's frame each way it crosses, so writes relayed carry at
      // least 2 × writes × 64 bytes past it; the excess is reported so a run near that line shows.
      if (stalled.length === 0) {
        await new Promise((resolve) => setTimeout(resolve, exchangeMs));
        const baseline = (await relay.carried()) - exchangeEnd;
        result.baselineBytes = baseline;
        result.excessBytes = relayBytes - baseline;
        result.path = relayBytes - baseline > 2 * writes * 64 ? "relay" : "direct";
      }
      const returned = { a: a.lines.all.length, b: b.lines.all.length };
      await backend.restart();
      await cut(false);
      const restored = Date.now();
      await Promise.all([done(a, steps.a, marks.a), done(b, steps.b, marks.b)]);
      // The reconnect clock's wait until each host's socket opened again; the restore counts from
      // the later of them.
      const online = await Promise.all([done(a, "online", marks.a), done(b, "online", marks.b)]);
      harness.reconnectAMs = online[0].at - restored;
      harness.reconnectBMs = online[1].at - restored;
      const connected = Math.max(...online.map((line) => line.at));
      // The idle after the exchange, never the one before the cut: counted from the exchange's end.
      const exchanged = (host: Host, step: string) =>
        host.lines.all.findIndex((line) => line.message === `drill ${step} done`) + 1;
      await Promise.all([
        done(a, "idle", exchanged(a, steps.a)),
        done(b, "idle", exchanged(b, steps.b)),
      ]);
      // Both idle: each one's writes landed, so a read of either answers all of both.
      // Counted from the last `idle done` of the exchange's tail, which the step above awaited.
      const settled = { a: a.lines.all.length, b: b.lines.all.length };
      await Promise.all([a.launch(["dump"]), b.launch(["dump"])]);
      const dumps = await Promise.all([done(a, "dump", settled.a), done(b, "dump", settled.b)]);
      result.restoreMs = Math.max(...dumps.map((line) => line.at)) - connected;
      // Enter at the end of `a`'s first block where both drills have the step and log their rows:
      // `b`'s answer holds the new block once its id shows there, and every answer after is judged
      // by `doubled`.
      const split = { a: a.lines.all.length, b: b.lines.all.length };
      if (pair[0] === "node" && pair[1] === "node") {
        await a.launch([`split:${mine.a}`]);
        await done(a, `split:${mine.a}`, split.a);
        const made = await a.lines.next((line) => line.message.startsWith("drill split "), split.a);
        const id = made.message.slice("drill split ".length);
        await Promise.all([a.launch(["idle"]), b.launch(["idle"])]);
        await Promise.all([done(a, "idle", split.a), done(b, "idle", split.b)]);
        await within(
          `b: ${mine.a}'s split block`,
          b.lines.next(
            (line) => line.message.startsWith("drill rows ") && line.message.includes(`"${id}"`),
            split.b,
          ),
        );
      }
      const judgedA = judged(a.lines.all, marks.a, returned.a, writes);
      const judgedB = judged(b.lines.all, marks.b, returned.b, writes);
      const wentBack = { a: judgedA.back, b: judgedB.back };
      result.wentBack = wentBack;
      const wrong = { a: judgedA.wrong, b: judgedB.wrong };
      result.wrong = wrong;
      const twice = {
        a: doubled(a.lines.all, marks.a, Number.POSITIVE_INFINITY),
        b: doubled(b.lines.all, marks.b, split.b, values.landed === undefined ? 0 : wrote.rows - 1),
      };
      result.doubled = twice;
      const landed = { a: dumped(a, settled.a), b: dumped(b, settled.b) };
      result.landed = landed;
      const held = [landed.a, landed.b].flatMap((pages) => [pages[mine.a], pages[mine.b]]);
      // docs/spec/principles.yaml, Deterministic; docs/spec/sync/peers.yaml, Released: each
      // device's own member row, which it minted, shows the other account's role change as the
      // deployment holds it, roomed or not, and both devices show every member alike.
      const roles =
        pair.every((kind) => kind === "node") && invited
          ? await reroled(a, b, { a: `${user}a`, b: `${user}b` })
          : true;
      result.roles = roles;
      const stood = b.lines.all.findLast((line) => line.message.startsWith("drill unstood "));
      const [answered = 0, fewest = 0] = (stood?.message.slice("drill unstood ".length) ?? "")
        .split(" ")
        .map(Number);
      if (values.unstood) result.unstood = { answered, fewest };
      result.pass =
        (!values.minted || !JSON.stringify(result.minted).includes("stalled")) &&
        (values.landed === undefined || (result.placed as { shown: boolean }).shown) &&
        (!values.between || !JSON.stringify(result.between).includes("stalled")) &&
        (!values.unstood || fewest >= 1) &&
        roles === true &&
        ab.length === writes &&
        ba.length === writes &&
        held.every((n) => n === writes) &&
        wentBack.a === 0 &&
        wentBack.b === 0 &&
        wrong.a === 0 &&
        wrong.b === 0 &&
        twice.a === 0 &&
        twice.b === 0;
      if (!result.pass) result.tail = tails(a, b);
    } catch (error) {
      result.pass = false;
      result.error = error instanceof Error ? error.message : String(error);
      result.tail = tails(a, b);
      process.stderr.write(`p2p run ${String(at)} failed: ${String(result.error)}\n`);
    } finally {
      if (result.pass !== true || values.logs) {
        const logs = join(TARGET, "logs");
        mkdirSync(logs, { recursive: true });
        for (const host of [a, b]) {
          const file = join(logs, `${String(process.pid)}-${String(at)}-${host.name}.log`);
          writeFileSync(file, host.lines.all.map((l) => `${String(l.at)} ${l.message}`).join("\n"));
        }
        // `tools/backend.ts` deletes its scratch directory, `backend.log` beside the database, on close.
        copyFileSync(
          join(dirname(backend.database), "backend.log"),
          join(logs, `${String(process.pid)}-${String(at)}-backend.log`),
        );
        result.logs = join(logs, `${String(process.pid)}-${String(at)}-*.log`);
      }
      // The result before the hosts close: a simulator's shutdown that never ends holds no answer.
      const line = JSON.stringify(result);
      process.stdout.write(`${line}\n`);
      appendFileSync(report, `${line}\n`);
      if (result.pass !== true) process.exitCode = 1;
      process.stderr.write(`p2p run ${String(at)}: teardown\n`);
      // A simulator's `simctl` call that never ends (iOS 27.3) holds every later one: the run ends
      // on it, its step line the last that host printed, and the provider, hops and deployment
      // still close.
      await closed(`run ${String(at)}'s teardown`, [a, b]);
      // A run that threw between its stop and its restart leaves the shared deployment down and
      // the network cut, and every later run's sign-in fails on them.
      if (backend.stopped) {
        await backend.restart();
        await cut(false);
      }
    }
  }
} finally {
  await meet?.end();
  for (const hop of hops) hop.end();
  relay.end();
  await unprovide();
  rmSync(PROJECT, { recursive: true, force: true });
  await backend.close();
}
