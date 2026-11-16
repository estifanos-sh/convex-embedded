import { mkdirSync, writeFileSync } from "node:fs";
import { createConnection, createServer, type Server, type Socket } from "node:net";
import { connect as connectTls } from "node:tls";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import type { Setting } from "./search";
import { BrowserReplica } from "./tabs/replica";
import { Verdict } from "./verdict";
import type { Handoff } from "../../../docs/spec/runtime/tabs.yaml";
import type { Unpushed } from "../../../docs/spec/sync/auth/partitions.yaml";
import type { Written } from "../../../docs/spec/storage/opfs.md";

const seed = makeFunctionReference<"mutation">("watch:seed");
const window = makeFunctionReference<"query">("watch:window");
const store = makeFunctionReference<"mutation">("attachments:store");
const list = makeFunctionReference<"query">("attachments:list");

/** The rows the device holds, as `PAGE`-row windows of one query. */
const ROWS = 2997;
const PAGE = 100;
/** Each row's body. */
const BODY = 64;
/** The bytes of the file each trial's offline mutation stores, a signature's size. */
const SIGNATURE = 24 * 1024;

type Listed = { n: number; file: string | null; sha256: string | null };

/** What `attachments:list` answers, each row's fields this check reads. */
function decodeListed(value: unknown): Listed[] {
  if (!Array.isArray(value)) throw new Error("attachments:list answered no array");
  return value.map((row: unknown) => {
    const { n, file, sha256 } = Object(row);
    return {
      n: typeof n === "number" ? n : -1,
      file: typeof file === "string" ? file : null,
      sha256: typeof sha256 === "string" ? sha256 : null,
    };
  });
}

/**
 * How a trial ends the page that held the store: `offline` and `online` load it again with the
 * deployment cut or reachable, `navigate` goes to another of the application's addresses,
 * `suspend` hides and shows the page in place, `relogin` navigates as `navigate` does, then
 * signs out and signs in as another user, as a login screen after a handoff does, and `called`
 * reloads offline as `offline` does and stays offline, the page visible and focused, so no page
 * event follows and the application's next call is what opens a held store again.
 */
type Mode = "offline" | "online" | "navigate" | "suspend" | "relogin" | "called";
const MODES: readonly Mode[] = ["offline", "online", "navigate", "suspend", "relogin", "called"];

/** One trial's outcome: the reopen, what the page threw, and the write once back online. */
interface Trial {
  readonly mode: Mode;
  readonly opened: boolean;
  /** The open's refusal: its code, name and message. */
  readonly refusal?: string;
  /** Whether the refusal was `StoreHeldError`: store files an ended worker still held. */
  readonly held: boolean;
  /** Whether a held open opened again: on the page's `online`, a sign-in, or a call (`called`). */
  readonly revived: boolean;
  readonly thrown: readonly string[];
  /** Whether the reopened page read the stored row, by a call and by a watch that never refused. */
  readonly listed: boolean;
  /** A watch's refusal after the reopen: a stored open error handed out again. */
  readonly rethrown?: string;
  /** Whether the deployment holds the write once, once the network returned. */
  readonly landed: boolean;
  /** Whether the identity signed in after the reopen was admitted (`relogin`). */
  readonly admitted?: boolean;
  /** The bytes the deployment sent from the reopen until the device was idle again. */
  readonly received: number;
}

/**
 * The device's network as one TCP hop to the deployment, which the check cuts and raises: cut, it
 * ends every connection it carries and refuses new ones, so the browser's socket and HTTP both
 * fail while the page itself, served from another origin, still loads. A target on `https` (a
 * cloud preview, which answers only TLS under its own host name) is dialed over TLS and each
 * request the device sends names that host, so the device itself speaks plain HTTP to the hop.
 */
export class Hop {
  private readonly live = new Set<Socket>();
  private down = false;
  /** The bytes the deployment sent the device through the hop. */
  received = 0;
  /** Resolved by the next bytes the device sends the deployment through the hop. */
  private sending: (() => void)[] = [];
  private server: Server | undefined;

  /**
   * `lag` delays what the deployment sends by that many milliseconds, in order, and `up` what the
   * device sends.
   */
  constructor(
    private readonly target: URL,
    private readonly lag = 0,
    private readonly up = 0,
  ) {}

  async open(): Promise<string> {
    const server = createServer((inbound) => {
      if (this.down) {
        inbound.destroy();
        return;
      }
      const outbound = this.dial();
      for (const socket of [inbound, outbound]) {
        this.live.add(socket);
        socket.on("close", () => this.live.delete(socket));
        socket.on("error", () => undefined);
      }
      inbound.on("data", (chunk: Buffer) => {
        const sent = this.named(chunk);
        if (this.up === 0) outbound.write(sent);
        else setTimeout(() => outbound.write(sent), this.up);
      });
      inbound.on("data", () => {
        for (const sent of this.sending.splice(0)) sent();
      });
      outbound.on("data", (chunk: Buffer) => {
        this.received += chunk.length;
      });
      if (this.lag === 0) outbound.pipe(inbound);
      else
        outbound.on("data", (chunk: Buffer) => {
          setTimeout(() => inbound.write(chunk), this.lag);
        });
      inbound.on("close", () => outbound.destroy());
      outbound.on("close", () => inbound.destroy());
    });
    this.server = server;
    await new Promise<void>((listening) => server.listen(0, "127.0.0.1", listening));
    const address = server.address();
    if (typeof address !== "object" || address === null) throw new Error("the hop has no port");
    return `http://127.0.0.1:${address.port}`;
  }

  private dial(): Socket {
    const { protocol, hostname, port } = this.target;
    return protocol === "https:"
      ? connectTls({ host: hostname, port: Number(port === "" ? 443 : port), servername: hostname })
      : createConnection(Number(port), hostname);
  }

  /** A request's head naming this hop becomes one naming the deployment. */
  private named(chunk: Buffer): Buffer {
    if (this.target.protocol !== "https:") return chunk;
    const head = chunk.toString("latin1");
    if (!/^(GET|POST|OPTIONS|PUT|HEAD) /.test(head)) return chunk;
    return Buffer.from(head.replace(/^Host: .*$/im, `Host: ${this.target.host}`), "latin1");
  }

  /** Resolves once the device next sends the deployment bytes. */
  sends(): Promise<void> {
    return new Promise((sent) => this.sending.push(sent));
  }

  cut(): void {
    this.down = true;
    for (const socket of this.live) socket.destroy();
    this.live.clear();
  }

  raise(): void {
    this.down = false;
  }

  close(): void {
    this.cut();
    this.server?.close();
  }
}

/**
 * The `reload` product check (browsers): a page that ends while it leads the store hands it to the
 * next whole, {@link Handoff} and {@link Written}. For each mode of `MODES`, a
 * browser on a fresh profile replicating through a `Hop` holds `ROWS` rows as `PAGE`-row windows
 * of `watch:window` and goes idle; then, `EMBEDDED_CHECKS_RELOADS` times (20):
 *
 * 1. it runs `attachments:store`, a replicated mutation storing a `SIGNATURE`-byte file, with the
 *    hop cut in `offline` (once its replication has left `online`);
 * 2. the page ends as the mode says, the next one opening its client as the page loads (`?open=`)
 *    while it renders the rows (`?render=`). It must open, or be refused `StoreHeldError` when
 *    WebKit had not yet closed every store file the ended worker held (`browser/opfs.ts`), throw
 *    nothing on the page, and read the stored row by a call and by a watch that never refuses;
 * 3. in `relogin`, the page signs out and another user signs in, whose identity must be admitted,
 *    a held open opening again on that call, once the write landed, since an unsent one stays in
 *    its user's partition ({@link Unpushed});
 * 4. the hop is raised; a held open must open again on the page's `online` (the browser's network
 *    blinking off and on), and the deployment must hold the row once, naming a file of the stored
 *    bytes.
 *
 * It counts the held reopens per mode, and fails on a refusal other than held or untyped, a held
 * page that stayed failed, a sign-in never admitted, a page error, a reopened page missing its row
 * or a watch rethrowing, or a lost write, and reports the bytes the deployment sent through the hop
 * while the device took up its rows and in each trial from the reopen until idle again. Waits are
 * bounded by `EMBEDDED_CHECKS_SETTLE_MS` as a hang guard; it writes
 * `PREFIX.backend.SCALE.reload.json` and exits 1 when red.
 */
export class ReloadCheck {
  constructor(
    private readonly setting: Setting,
    private readonly browser: string,
    /** The browser devices' built page (`bench/tabs.config.ts`). */
    private readonly built: string,
    private readonly trials: number,
  ) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "reload", this.browser);
    let stage = "seed";
    const guard = setTimeout(
      () => verdict.fail(`the reload check stalled past its guard at ${stage}`),
      guardMs,
    );
    let current: BrowserReplica | undefined;
    const settles = <T>(waited: Promise<T>, what: string): Promise<T> =>
      Promise.race([
        waited,
        new Promise<never>((_, reject) =>
          setTimeout(
            () =>
              reject(
                new Error(
                  `${what} did not settle: ${JSON.stringify(current?.state())} ${current?.fault ?? ""}`,
                ),
              ),
            settleMs,
          ),
        ),
      ]);
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    // A page a mutation keeps the seed under the deployment's write rate.
    for (let at = 0; at < ROWS; at += PAGE)
      await hosted.mutation(seed, { run, count: Math.min(PAGE, ROWS - at), bytes: BODY, from: at });

    const results: Trial[] = [];
    /** The bytes each mode's device received while it took up its rows. */
    const held: Record<string, number> = {};
    let n = 0;
    for (const mode of MODES) {
      const hop = new Hop(new URL(url));
      const device = new BrowserReplica(
        this.browser,
        join(stores, `reload-${run}-${mode}`),
        this.built,
        await hop.open(),
        1,
        `?render=${ROWS}`,
      );
      current = device;
      try {
        stage = `${mode} held`;
        await device.open(true);
        if (mode === "relogin" && !(await settles(device.signIn(`a-${run}`), "the first sign-in")))
          throw new Error("the deployment did not admit the first sign-in");
        let holding = 0;
        for (let lo = 0; lo < ROWS; lo += PAGE) {
          const args = { run, lo, hi: lo + PAGE };
          device.watch(window, args, () => {});
          const answer = await settles(
            device.until(window, args, (rows) => Array.isArray(rows) && rows.length > 0),
            `rows from ${lo}`,
          );
          holding += Array.isArray(answer) ? answer.length : 0;
        }
        if (holding !== ROWS) throw new Error(`the device held ${holding} of ${ROWS} rows`);
        await settles(device.idle(), "idle");
        held[mode] = hop.received;
        for (let trial = 0; trial < this.trials; trial += 1) {
          n += 1;
          stage = `${mode} trial ${trial} write`;
          if (mode === "offline" || mode === "called") {
            hop.cut();
            await settles(
              device.reach(({ replication }) => replication.status !== "online"),
              "leaving online",
            );
          }
          const bytes = new Uint8Array(SIGNATURE);
          crypto.getRandomValues(bytes);
          await device.mutation(store, { run, n, bytes: bytes.buffer, type: "image/png" });
          if (mode === "relogin") await settles(device.idle(), "the write landing");

          stage = `${mode} trial ${trial} reopen`;
          const before = device.thrown.length;
          const sent = hop.received;
          device.refused = undefined;
          let refusal: string | undefined;
          if (mode === "suspend") await device.suspend();
          else
            refusal = await settles(
              device.reload(mode === "navigate" || mode === "relogin" ? n : undefined),
              "the reopen",
            );
          const held =
            refusal?.startsWith("EMBEDDED_STORAGE ConvexEmbeddedStoreHeldError") === true;
          let revived = false;
          let admitted: boolean | undefined;
          if (mode === "relogin") {
            // As an application's login screen after a handoff: it signs out, then another user
            // signs in, and a held open opens again on that call.
            stage = `${mode} trial ${trial} relogin`;
            await device.signOut();
            admitted = await settles(device.signIn(`b-${run}-${n}`), "the sign-in").catch(
              () => false,
            );
            revived = held && admitted;
          } else if (held && mode === "called") {
            stage = `${mode} trial ${trial} call`;
            revived = await settles(device.query(list, { run }), "the call on a held store").then(
              (rows) => decodeListed(rows).some((row) => row.n === n && row.file !== null),
              () => false,
            );
          } else if (held) {
            stage = `${mode} trial ${trial} revive`;
            hop.raise();
            await device.reconnect();
            revived = await settles(
              device.reach(({ local }) => local.status === "ready").then(() => true),
              "the revived open",
            ).catch(() => false);
          }
          let listed = false;
          if (refusal === undefined || revived) {
            const called = decodeListed(await settles(device.query(list, { run }), "the list"));
            const watched = decodeListed(
              await settles(
                device.until(list, { run }, (rows) =>
                  decodeListed(rows).some((row) => row.n === n),
                ),
                "the watched list",
              ).catch(() => []),
            );
            listed =
              called.some((row) => row.n === n && row.file !== null) &&
              watched.some((row) => row.n === n && row.file !== null);
          }
          const rethrown = device.refused;
          const thrown = device.thrown.slice(before).filter((error) => error.startsWith("page: "));

          stage = `${mode} trial ${trial} back`;
          hop.raise();
          if (refusal === undefined || revived) await settles(device.idle(), "idle once back");
          const rows = decodeListed(await hosted.query(list, { run }));
          const landed = rows.filter((row) => row.n === n && row.sha256 !== null).length === 1;
          const result: Trial = {
            mode,
            opened: refusal === undefined,
            ...(refusal === undefined ? {} : { refusal }),
            held,
            revived,
            thrown,
            listed,
            ...(rethrown === undefined ? {} : { rethrown }),
            landed,
            ...(admitted === undefined ? {} : { admitted }),
            received: hop.received - sent,
          };
          results.push(result);
          console.error(`reload: ${this.browser} ${mode} ${trial}: ${JSON.stringify(result)}`);
        }
      } finally {
        await device.destroy().catch(() => undefined);
        hop.close();
      }
    }
    clearTimeout(guard);

    const failures: string[] = [];
    const counts: Record<string, Record<string, number>> = {};
    for (const mode of MODES) {
      const ran = results.filter((trial) => trial.mode === mode);
      const count = (counted: (trial: Trial) => boolean) => ran.filter(counted).length;
      const tally = {
        trials: ran.length,
        held: count((trial) => trial.held),
        untyped: count((trial) => !trial.opened && !trial.held),
        dead: count((trial) => trial.held && !trial.revived),
        unadmitted: count((trial) => trial.admitted === false),
        threw: count((trial) => trial.thrown.length > 0),
        unlisted: count((trial) => (trial.opened || trial.revived) && !trial.listed),
        rethrown: count((trial) => trial.rethrown !== undefined),
        lost: count((trial) => !trial.landed),
      };
      counts[mode] = tally;
      const of = `of ${tally.trials} ${mode}`;
      console.error(`reload: ${tally.held} ${of} reopens met store files an ended worker held`);
      if (tally.untyped > 0) failures.push(`${tally.untyped} ${of} reopens failed other than held`);
      if (tally.dead > 0) failures.push(`${tally.dead} ${of} held pages stayed failed`);
      if (tally.unadmitted > 0)
        failures.push(`${tally.unadmitted} ${of} sign-ins after the reopen were never admitted`);
      if (tally.threw > 0) failures.push(`${tally.threw} ${of} reopens threw on the page`);
      if (tally.unlisted > 0) failures.push(`${tally.unlisted} ${of} reopens missed the row`);
      if (tally.rethrown > 0) failures.push(`${tally.rethrown} ${of} reopens had a watch refuse`);
      if (tally.lost > 0) failures.push(`${tally.lost} ${of} writes did not land`);
    }
    for (const failure of failures) console.error(`reload: ${failure}`);
    const row: Row = {
      browser: this.browser,
      scale,
      subject: "embedded",
      workload: "reload",
      phase: "once",
      ops: results.length,
      ms: performance.now() - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: this.browser,
      rows: [row],
      scale,
      counts,
      held,
      trials: results,
      check: { pass: failures.length === 0, failures },
    };
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.reload.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
