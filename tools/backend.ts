// A private local Convex backend: the `convex-local-backend` binary the Convex CLI caches, on two
// free ports with an instance secret and admin key of its own, so it never contends for a fixed
// port with another checkout's backend and never reaches a cloud deployment. Nothing it holds
// outlives it.
import { execFileSync, spawn, type ChildProcess } from "node:child_process";
import { randomBytes } from "node:crypto";
import { existsSync, mkdtempSync, openSync, readdirSync, rmSync } from "node:fs";
import { createServer } from "node:net";
import { homedir, tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";

const BINARIES = join(homedir(), ".cache/convex/binaries");
// How long a backend may take to answer once started; only a hang guard.
const STARTUP_MS = 60_000;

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

const cached = (): string[] =>
  existsSync(BINARIES)
    ? readdirSync(BINARIES)
        .sort()
        .map((release) => join(BINARIES, release, "convex-local-backend"))
        .filter((path) => existsSync(path))
    : [];

export class Backend {
  readonly url: string;
  readonly key: string;
  /** The SQLite file it persists to, which the bench reads its revision counts from. */
  readonly database: string;
  #process: ChildProcess;
  readonly #scratch: string;
  /** How it was started, so a restart runs it again on the same ports and storage. */
  readonly #start: () => ChildProcess;

  private constructor(url: string, key: string, scratch: string, start: () => ChildProcess) {
    this.url = url;
    this.key = key;
    this.database = join(scratch, "db.sqlite3");
    this.#scratch = scratch;
    this.#start = start;
    this.#process = start();
  }

  /** What points the Convex CLI at this backend instead of `.env.local`'s deployment. */
  get env(): Record<string, string> {
    return {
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
    const binary = cached().at(-1) ?? (await Backend.download(convex, cwd));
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
    const log = openSync(join(scratch, "backend.log"), "w");
    const start = () =>
      spawn(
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
        // check seeds more than one slice reads in one burst.
        {
          stdio: ["ignore", log, log],
          env: { ...process.env, MAX_BYTES_WRITTEN_PER_SECOND: String(1 << 30) },
        },
      );
    const backend = new Backend(`http://127.0.0.1:${cloud}`, key, scratch, start);
    try {
      await backend.#ready(signal);
    } catch (error) {
      await backend.close();
      throw error;
    }
    return backend;
  }

  /** Have the CLI fetch the binary: one anonymous local deployment's push, on free ports. */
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
        ],
        { cwd, env, stdio: "inherit" },
      );
    } finally {
      if (!present) rmSync(scaffold, { force: true });
    }
    const found = cached().at(-1);
    if (found === undefined) throw new Error(`no convex-local-backend under ${BINARIES}`);
    return found;
  }

  async #ready(signal?: AbortSignal): Promise<void> {
    const deadline = performance.now() + STARTUP_MS;
    while (performance.now() < deadline) {
      signal?.throwIfAborted();
      if (this.#process.exitCode !== null) {
        throw new Error(`convex-local-backend exited ${this.#process.exitCode}`);
      }
      try {
        if ((await fetch(`${this.url}/version`, { signal })).ok) return;
      } catch {}
      await sleep(200, undefined, { signal });
    }
    throw new Error(`convex-local-backend: no answer on ${this.url}`);
  }

  /** A counter `/metrics` serves since the backend started, its series summed. */
  async metric(name: string): Promise<number> {
    const text = await (await fetch(`${this.url}/metrics`)).text();
    const sample = new RegExp(`^convex_local_backend_${name}(?:\\{[^}]*\\})? (\\S+)$`, "gm");
    return [...text.matchAll(sample)].reduce((sum, [, value]) => sum + Number(value), 0);
  }

  /** Stop the backend and start it again on its ports and what it persisted, as a deployment restarts. */
  async restart(): Promise<void> {
    await this.stop();
    this.#process = this.#start();
    await this.#ready();
  }

  /** Stop the backend, keeping what it persisted until `close`. */
  async stop(): Promise<void> {
    if (this.#process.exitCode === null && this.#process.signalCode === null) {
      const exited = new Promise((resolve) => this.#process.once("exit", resolve));
      this.#process.kill();
      await exited;
    }
  }

  async close(): Promise<void> {
    await this.stop();
    rmSync(this.#scratch, { recursive: true, force: true });
  }

  async [Symbol.asyncDispose](): Promise<void> {
    await this.close();
  }
}
