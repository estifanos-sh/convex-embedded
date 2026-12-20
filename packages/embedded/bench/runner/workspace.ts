import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { availableParallelism, tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { parseEnv } from "node:util";

import { Slots } from "./slots.ts";

/** The checkout the bench runs in, and how it runs the programs it drives. */
export class Workspace {
  readonly root = resolve(import.meta.dirname, "../../../..");
  readonly package = join(this.root, "packages/embedded");

  private readonly slots = new Slots(availableParallelism());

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

  /** Run a program to its end with the terminal; resolve its exit code. */
  run(
    program: string,
    args: readonly string[],
    options: { cwd?: string; env?: NodeJS.ProcessEnv } = {},
  ): Promise<number> {
    return new Promise((done, fail) => {
      const child = spawn(program, args, {
        cwd: options.cwd ?? this.root,
        env: options.env ?? this.environment(),
        stdio: "inherit",
      });
      child.once("error", fail);
      child.once("exit", (code, signal) => done(code ?? (signal === null ? 1 : 128)));
    });
  }

  /** Run a program to its end; fail the bench when it fails. */
  async must(
    program: string,
    args: readonly string[],
    options: { cwd?: string; env?: NodeJS.ProcessEnv } = {},
  ): Promise<void> {
    const code = await this.run(program, args, options);
    if (code !== 0) throw new Error(`${program} ${args.join(" ")} exited ${code}`);
  }

  /** A program's standard output; `check` fails the bench when the program fails, and its
   * standard error passes through unless `quiet`. */
  read(
    program: string,
    args: readonly string[],
    options: { cwd?: string; env?: NodeJS.ProcessEnv; check?: boolean; quiet?: boolean } = {},
  ): string {
    const ran = spawnSync(program, args, {
      cwd: options.cwd ?? this.root,
      env: options.env ?? this.environment(),
      encoding: "utf8",
      maxBuffer: 1 << 30,
      stdio: ["ignore", "pipe", options.quiet === true ? "ignore" : "inherit"],
    });
    if ((options.check ?? true) && ran.status !== 0) {
      throw new Error(`${program} ${args.join(" ")} exited ${ran.status ?? ran.signal}`);
    }
    return ran.stdout ?? "";
  }

  /** A program's standard output and exit code, its standard error passed through. */
  outcome(
    program: string,
    args: readonly string[],
    extra: Record<string, string> = {},
  ): { output: string; code: number } {
    const ran = spawnSync(program, args, {
      cwd: this.root,
      env: this.environment(extra),
      encoding: "utf8",
      maxBuffer: 1 << 30,
      stdio: ["ignore", "pipe", "inherit"],
    });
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
          const temporary = mkdtempSync(join(tmpdir(), "bench-job-"));
          const child = spawn(program, args, {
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
            rmSync(temporary, { recursive: true, force: true });
            done({
              output: Buffer.concat(chunks).toString("utf8"),
              code: code ?? (signal === null ? 1 : 128),
            });
          });
        }),
    );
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
