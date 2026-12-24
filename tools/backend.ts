// A private local Convex backend: the `convex-local-backend` binary the Convex CLI caches, on two
// free ports with an instance secret and admin key of its own, so it never contends for a fixed
// port with another checkout's backend and never reaches a cloud deployment. Nothing it holds
// outlives it.
import { execFileSync, spawn, type ChildProcess } from "node:child_process";
import { randomBytes } from "node:crypto";
import {
  closeSync,
  existsSync,
  fstatSync,
  mkdtempSync,
  openSync,
  readSync,
  rmSync,
  watch,
} from "node:fs";
import { createServer } from "node:net";
import { setTimeout as pause } from "node:timers/promises";
import { homedir, tmpdir } from "node:os";
import { join } from "node:path";

const BINARIES = join(homedir(), ".cache/convex/binaries");
/**
 * The one Convex backend release every check compares against, so a gate's verdict names a known
 * Convex and moves only when this line does.
 */
const RELEASE = "precompiled-2026-12-17-eff3605";
const PINNED = join(BINARIES, RELEASE, "convex-local-backend");
/** The line the backend logs as it starts its HTTP server, which can precede the port's bind. */
const LISTENING = /\bbackend listening on /;
/** The harness's pace between asks of a port the backend logged but has not bound yet. */
const BINDING = 10;

const port = (): Promise<number> =>
  new Promise((resolve, reject) => {
    const server = createServer();
    server.once("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const address = server.address();
      server.close(() =>
        typeof address === "object" && address !== null ? resolve(address.port) : reject(address),
      );
    });
  });

/**
 * `started` until the backend logs its port bound and answers `/version`, or exits; `stopped` once
 * its process exited, what it persisted kept for a restart; `closed` once that is removed.
 */
type BackendState =
  | { kind: "started"; process: ChildProcess; from: number }
  | { kind: "ready"; process: ChildProcess }
  | { kind: "stopped" }
  | { kind: "closed" };

/** A started backend's process, and where its log stood as it started. */
type Started = { process: ChildProcess; from: number };

export class Backend {
  readonly url: string;
  readonly key: string;
  /** The SQLite file it persists to, which the bench reads its revision counts from. */
  readonly database: string;
  #state: BackendState;
  readonly #scratch: string;
  /** How it was started, so a restart runs it again on the same ports and storage. */
  readonly #start: () => Started;

  private constructor(url: string, key: string, scratch: string, start: () => Started) {
    this.url = url;
    this.key = key;
    this.database = join(scratch, "db.sqlite3");
    this.#scratch = scratch;
    this.#start = start;
    this.#state = { kind: "started", ...start() };
  }

  /**
   * What points the Convex CLI at this backend instead of `.env.local`'s deployment. `CI` marks
   * the run scripted, so the CLI writes no docs block into an `AGENTS.md` or `CLAUDE.md` when an
   * agent runs it (convex 1.51.2).
   */
  get env(): Record<string, string> {
    return {
      CI: "1",
      CONVEX_DEPLOYMENT: "",
      CONVEX_DEPLOY_KEY: "",
      CONVEX_SELF_HOSTED_URL: this.url,
      CONVEX_SELF_HOSTED_ADMIN_KEY: this.key,
    };
  }

  /**
   * Start a backend named `name`; `cwd` is where the Convex CLI `convex` runs if it must fetch one.
   * Aborting `signal` while it starts kills the child and removes its scratch directory.
   */
  static async open(
    name: string,
    convex: string,
    cwd: string,
    ports?: readonly [number, number],
    signal?: AbortSignal,
  ): Promise<Backend> {
    const binary = existsSync(PINNED) ? PINNED : await Backend.download(convex, cwd);
    const secret = randomBytes(32).toString("hex");
    const key = execFileSync(binary, [
      "keygen",
      "admin-key",
      "--instance-name",
      name,
      "--instance-secret",
      secret,
    ])
      .toString()
      .trim();
    const [cloud, site] = ports ?? [await port(), await port()];
    const scratch = mkdtempSync(join(tmpdir(), `convex-backend-${name}-`));
    const log = join(scratch, "backend.log");
    const start = (): Started => {
      const written = openSync(log, "a");
      const from = fstatSync(written).size;
      const child = spawn(
        binary,
        [
          "--port",
          String(cloud),
          "--site-proxy-port",
          String(site),
          "--instance-name",
          name,
          "--instance-secret",
          secret,
          "--local-storage",
          join(scratch, "storage"),
          "--disable-beacon",
          join(scratch, "db.sqlite3"),
        ],
        // A plan's write rate (4 MiB/s) is throughput, not a transaction's semantics: the `reset`
        // check seeds more than one slice reads in one burst. The backend writes its log to the
        // file itself: drained through this process, a caller blocking its event loop (an
        // `execFileSync` of `convex dev`) would stall the backend on a full pipe.
        {
          stdio: ["ignore", written, written],
          env: { ...process.env, MAX_BYTES_WRITTEN_PER_SECOND: String(1 << 30) },
        },
      );
      closeSync(written);
      return { process: child, from };
    };
    const backend = new Backend(`http://127.0.0.1:${cloud}`, key, scratch, start);
    try {
      await backend.#ready(signal);
    } catch (error) {
      await backend.close();
      throw error;
    }
    return backend;
  }

  /** Have the CLI fetch the pinned release: one anonymous local deployment's push, on free ports. */
  static async download(convex: string, cwd: string): Promise<string> {
    const scaffold = join(cwd, "convex/tsconfig.json");
    const present = existsSync(scaffold);
    const env: NodeJS.ProcessEnv = { ...process.env, CONVEX_AGENT_MODE: "anonymous" };
    delete env.CONVEX_DEPLOYMENT;
    try {
      execFileSync(
        convex,
        [
          "dev",
          "--once",
          "--typecheck",
          "disable",
          "--local-cloud-port",
          String(await port()),
          "--local-site-port",
          String(await port()),
          "--local-backend-version",
          RELEASE,
        ],
        { cwd, env, stdio: "inherit" },
      );
    } finally {
      if (!present) rmSync(scaffold, { force: true });
    }
    if (!existsSync(PINNED))
      throw new Error(`no convex-local-backend ${RELEASE} under ${BINARIES}`);
    return PINNED;
  }

  /** Ends on the backend's line that it listens and its first `/version` answer, or on its exit
   * or `signal`'s abort. The line can precede the port's bind, so a refused `/version` is asked
   * again while the backend lives. */
  async #ready(signal?: AbortSignal): Promise<void> {
    if (this.#state.kind !== "started")
      throw new Error(`convex-local-backend is ${this.#state.kind}, not started`);
    const { process: child, from } = this.#state;
    signal?.throwIfAborted();
    if (child.exitCode !== null || child.signalCode !== null)
      throw new Error(`convex-local-backend exited ${child.exitCode ?? child.signalCode}`);
    const log = join(this.#scratch, "backend.log");
    const read = openSync(log, "r");
    let at = from;
    let line = "";
    await new Promise<void>((resolve, reject) => {
      const watcher = watch(log);
      const end = (): void => {
        child.off("exit", exited);
        watcher.close();
        closeSync(read);
        signal?.removeEventListener("abort", aborted);
      };
      const failed = (error: Error): void => {
        end();
        reject(error);
      };
      const exited = (code: number | null, killed: NodeJS.Signals | null): void => {
        end();
        reject(new Error(`convex-local-backend exited ${code ?? killed}`));
      };
      const aborted = (): void => {
        end();
        reject(signal?.reason);
      };
      // The unfinished last line is carried, since a write can end mid-line.
      const heard = (): void => {
        const appended = Buffer.alloc(Math.max(0, fstatSync(read).size - at));
        at += readSync(read, appended, 0, appended.length, at);
        const text = line + appended.toString();
        if (LISTENING.test(text)) {
          end();
          resolve();
          return;
        }
        line = text.slice(text.lastIndexOf("\n") + 1);
      };
      child.once("exit", exited);
      watcher.on("change", heard);
      watcher.on("error", failed);
      signal?.addEventListener("abort", aborted, { once: true });
      heard();
    });
    let version: Response | undefined;
    while (version === undefined) {
      try {
        version = await fetch(`${this.url}/version`, { signal });
      } catch (error) {
        const refused = Reflect.get(Object(Object(error).cause), "code") === "ECONNREFUSED";
        if (!refused || child.exitCode !== null || child.signalCode !== null) throw error;
        await pause(BINDING);
      }
    }
    if (!version.ok) throw new Error(`convex-local-backend: /version answered ${version.status}`);
    if (this.#state.kind === "started" && this.#state.process === child)
      this.#state = { kind: "ready", process: child };
  }

  /**
   * A counter `/metrics` serves since the backend started, its series carrying `labels` summed. No
   * such series is a counter or label the backend renamed, never a count of 0.
   */
  async metric(name: string, labels: Readonly<Record<string, string>> = {}): Promise<number> {
    if (this.#state.kind !== "ready")
      throw new Error(`convex-local-backend is ${this.#state.kind}, not ready`);
    const text = await (await fetch(`${this.url}/metrics`)).text();
    const sample = new RegExp(`^convex_local_backend_${name}(?:\\{([^}]*)\\})? (\\S+)$`, "gm");
    const carried = Object.entries(labels).map(([label, value]) => `${label}="${value}"`);
    const series = [...text.matchAll(sample)].filter(([, held = ""]) =>
      carried.every((label) => held.split(",").includes(label)),
    );
    if (series.length === 0)
      throw new Error(`convex-local-backend serves no ${name}{${carried.join(",")}}`);
    return series.reduce((sum, [, , value]) => sum + Number(value), 0);
  }

  /** Stop the backend and start it again on its ports and what it persisted, as a deployment restarts. */
  async restart(): Promise<void> {
    if (this.#state.kind === "closed") throw new Error("convex-local-backend is closed");
    await this.stop();
    this.#state = { kind: "started", ...this.#start() };
    await this.#ready();
  }

  /** Whether `stop` ended it and no `restart` has started it again. */
  get stopped(): boolean {
    return this.#state.kind === "stopped";
  }

  /** Stop the backend, keeping what it persisted until `close`. */
  async stop(): Promise<void> {
    if (this.#state.kind !== "started" && this.#state.kind !== "ready") return;
    const child = this.#state.process;
    if (child.exitCode === null && child.signalCode === null) {
      const exited = new Promise((resolve) => child.once("exit", resolve));
      child.kill();
      await exited;
    }
    this.#state = { kind: "stopped" };
  }

  async close(): Promise<void> {
    if (this.#state.kind === "closed") return;
    await this.stop();
    this.#state = { kind: "closed" };
    rmSync(this.#scratch, { recursive: true, force: true });
  }

  async [Symbol.asyncDispose](): Promise<void> {
    await this.close();
  }
}
