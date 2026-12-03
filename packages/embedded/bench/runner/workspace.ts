import { execFileSync, spawn, spawnSync, type Serializable } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { availableParallelism, tmpdir } from "node:os";
import { basename, join, resolve } from "node:path";
import { parseEnv } from "node:util";

import { getTimerTime } from "../../src/lib/time.ts";
import type { LogTail } from "../logtail.ts";
import { Slots } from "./slots.ts";

/** One child process of a profiled race: wall milliseconds and the user and system CPU seconds
 * of it and its descendants, as `/usr/bin/time -l` reports them. A report only. */
export interface Step {
  name: string;
  wall: number;
  user: number;
  system: number;
}

/** The checkout the bench runs in, and how it runs the programs it drives. */
export class Workspace {
  readonly root = resolve(import.meta.dirname, "../../../..");
  readonly package = join(this.root, "packages/embedded");

  /** Set by a race that reports its steps: every child runs under `/usr/bin/time -l` and lands
   * here. */
  steps: Step[] | undefined;

  private readonly slots = new Slots(availableParallelism());

  /** The program and arguments to spawn, and what to call once it exits. */
  private measure(
    program: string,
    args: readonly string[],
  ): { program: string; args: readonly string[]; done: () => void } {
    const steps = this.steps;
    if (steps === undefined) return { program, args, done: () => {} };
    const directory = mkdtempSync(join(tmpdir(), "step-"));
    const file = join(directory, "time");
    const started = getTimerTime();
    return {
      program: "/usr/bin/time",
      args: ["-l", "-o", file, program, ...args],
      done: () => {
        const wall = getTimerTime() - started;
        const text = existsSync(file) ? readFileSync(file, "utf8") : "";
        const user = Number(/([\d.]+)\s+user/.exec(text)?.[1] ?? 0);
        const system = Number(/([\d.]+)\s+sys/.exec(text)?.[1] ?? 0);
        rmSync(directory, { recursive: true, force: true });
        const name = [basename(program), ...args].join(" ").replace(/\s+/g, " ").slice(0, 64);
        steps.push({ name, wall, user, system });
      },
    };
  }

  /** Where the bench writes its reports, runs and fetched traces. */
  get scratch(): string {
    const directory = join(this.root, "target/bench");
    mkdirSync(directory, { recursive: true });
    return directory;
  }

  get target(): string {
    const configured = process.env.CARGO_TARGET_DIR;
    return configured === undefined || configured === ""
      ? join(this.root, "target")
      : resolve(this.root, configured);
  }

  get vp(): string {
    return join(this.root, "node_modules/.bin/vp");
  }

  /** A package binary from `node_modules/.bin`, the package's before the root's. */
  bin(name: string): string {
    for (const base of [this.package, this.root]) {
      const candidate = join(base, "node_modules/.bin", name);
      if (existsSync(candidate)) return candidate;
    }
    return name;
  }

  /** The process environment over the checkout's `.env.local`: a variable already set wins. */
  environment(extra: Record<string, string> = {}): NodeJS.ProcessEnv {
    const path = join(this.root, ".env.local");
    const file = existsSync(path) ? parseEnv(readFileSync(path, "utf8")) : {};
    const set = Object.fromEntries(
      Object.entries(process.env).filter(([, value]) => value !== undefined && value.trim() !== ""),
    );
    return { ...process.env, ...file, ...set, ...extra };
  }

  /**
   * Run a program to its end with the terminal; resolve its exit code. With `message`, the program
   * is given a channel, and each message it sends is handed over with a way to answer it. With
   * `signal`, the program is killed when it aborts.
   */
  run(
    program: string,
    args: readonly string[],
    options: {
      cwd?: string;
      env?: NodeJS.ProcessEnv;
      message?: (sent: unknown, answer: (reply: Serializable) => void) => void;
      tails?: readonly LogTail[];
      signal?: AbortSignal;
    } = {},
  ): Promise<number> {
    return new Promise((done, fail) => {
      const { message, tails = [] } = options;
      const input = tails.length === 0 ? "inherit" : "pipe";
      const measured = this.measure(program, args);
      const child = spawn(measured.program, measured.args, {
        cwd: options.cwd ?? this.root,
        env: options.env ?? this.environment(),
        stdio:
          message === undefined
            ? [input, "inherit", "inherit"]
            : [input, "inherit", "inherit", "ipc"],
        ...(options.signal === undefined ? {} : { signal: options.signal }),
      });
      const wake = child.stdin;
      if (wake !== null)
        for (const tail of tails) {
          tail.attach(wake);
          child.once("exit", () => tail.detach(wake));
        }
      if (message !== undefined)
        child.on("message", (sent) => message(sent, (reply) => child.send(reply)));
      child.once("error", fail);
      child.once("exit", (code, signal) => {
        measured.done();
        done(code ?? (signal === null ? 1 : 128));
      });
    });
  }

  /** Run a program to its end; fail the bench when it fails. */
  async must(
    program: string,
    args: readonly string[],
    options: {
      cwd?: string;
      env?: NodeJS.ProcessEnv;
      tails?: readonly LogTail[];
      signal?: AbortSignal;
    } = {},
  ): Promise<void> {
    const code = await this.run(program, args, options);
    if (code !== 0) throw new Error(`${program} ${args.join(" ")} exited ${code}`);
  }

  /** A program's standard output and error as one transcript, and its exit code; the program is
   * killed when `signal` aborts. */
  transcript(
    program: string,
    args: readonly string[],
    options: { cwd: string; env: NodeJS.ProcessEnv; signal: AbortSignal },
  ): Promise<{ text: string; code: number }> {
    return new Promise((done, fail) => {
      const measured = this.measure(program, args);
      const child = spawn(measured.program, measured.args, {
        cwd: options.cwd,
        env: options.env,
        signal: options.signal,
        stdio: ["ignore", "pipe", "pipe"],
      });
      const chunks: Buffer[] = [];
      child.stdout.on("data", (chunk: Buffer) => chunks.push(chunk));
      child.stderr.on("data", (chunk: Buffer) => chunks.push(chunk));
      child.once("error", fail);
      child.once("close", (code, signal) => {
        measured.done();
        done({
          text: Buffer.concat(chunks).toString("utf8"),
          code: code ?? (signal === null ? 1 : 128),
        });
      });
    });
  }

  /** A program's standard output; `check` fails the bench when the program fails, and its
   * standard error passes through unless `quiet`. */
  read(
    program: string,
    args: readonly string[],
    options: { cwd?: string; env?: NodeJS.ProcessEnv; check?: boolean; quiet?: boolean } = {},
  ): string {
    const measured = this.measure(program, args);
    const ran = spawnSync(measured.program, measured.args, {
      cwd: options.cwd ?? this.root,
      env: options.env ?? this.environment(),
      encoding: "utf8",
      maxBuffer: 1 << 30,
      stdio: ["ignore", "pipe", options.quiet === true ? "ignore" : "inherit"],
    });
    measured.done();
    if ((options.check ?? true) && ran.status !== 0) {
      throw new Error(`${program} ${args.join(" ")} exited ${ran.status ?? ran.signal}`);
    }
    return ran.stdout ?? "";
  }

  /** `read` without holding the process: the program's standard output once it exits. */
  capture(
    program: string,
    args: readonly string[],
    env: Record<string, string> = {},
    check = true,
  ): Promise<string> {
    return new Promise((done, fail) => {
      const measured = this.measure(program, args);
      const child = spawn(measured.program, measured.args, {
        cwd: this.root,
        env: this.environment(env),
        stdio: ["ignore", "pipe", "inherit"],
      });
      const chunks: Buffer[] = [];
      child.stdout.on("data", (chunk: Buffer) => chunks.push(chunk));
      child.once("error", fail);
      child.once("exit", (code, signal) => {
        measured.done();
        if (code === 0 || !check) done(Buffer.concat(chunks).toString("utf8"));
        else fail(new Error(`${program} ${args.join(" ")} exited ${code ?? signal}`));
      });
    });
  }

  /** A program's standard output and exit code, its standard error passed through. */
  outcome(
    program: string,
    args: readonly string[],
    extra: Record<string, string> = {},
  ): { output: string; code: number } {
    const measured = this.measure(program, args);
    const ran = spawnSync(measured.program, measured.args, {
      cwd: this.root,
      env: this.environment(extra),
      encoding: "utf8",
      maxBuffer: 1 << 30,
      stdio: ["ignore", "pipe", "inherit"],
    });
    measured.done();
    return { output: ran.stdout ?? "", code: ran.status ?? 1 };
  }

  /**
   * `outcome` beside other jobs: at most one child a core runs at once, each with a temporary
   * directory of its own (the harnesses name their stores by gate alone).
   */
  job(
    program: string,
    args: readonly string[],
    extra: Record<string, string> = {},
  ): Promise<{ output: string; code: number }> {
    return this.slots.run(
      () =>
        new Promise((done, fail) => {
          const temporary = mkdtempSync(join(tmpdir(), "wracetime-job-"));
          const measured = this.measure(program, args);
          const child = spawn(measured.program, measured.args, {
            cwd: this.root,
            env: this.environment({ ...extra, TMPDIR: temporary }),
            stdio: ["ignore", "pipe", "inherit"],
          });
          const chunks: Buffer[] = [];
          child.stdout.on("data", (chunk: Buffer) => chunks.push(chunk));
          child.once("error", (error) => {
            rmSync(temporary, { recursive: true, force: true });
            fail(error);
          });
          child.once("exit", (code, signal) => {
            measured.done();
            rmSync(temporary, { recursive: true, force: true });
            done({
              output: Buffer.concat(chunks).toString("utf8"),
              code: code ?? (signal === null ? 1 : 128),
            });
          });
        }),
    );
  }

  /** A program's standard output, or "" when it cannot run; never fails. */
  quiet(program: string, args: readonly string[]): string {
    try {
      return execFileSync(program, args, { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] });
    } catch {
      return "";
    }
  }

  /** A shipped artifact through `tools/build.ts`, which verifies its profile. */
  build(...args: string[]): Promise<void> {
    return this.must("node", [join(this.root, "tools/build.ts"), ...args]);
  }

  /** `cargo build` of a bench-only binary into the checkout's target directory. */
  cargo(...args: string[]): Promise<void> {
    return this.must("cargo", ["build", ...args], {
      env: this.environment({ CARGO_TARGET_DIR: this.target }),
    });
  }
}
