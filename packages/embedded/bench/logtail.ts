import { spawn, type ChildProcess } from "node:child_process";
import { closeSync, openSync, writeSync } from "node:fs";
import type { Writable } from "node:stream";

const WAKE = Buffer.of(0);

/** The log child's output in a file, and one byte to each attached check after every chunk. */
export class LogTail {
  readonly #wakes = new Set<Writable>();
  readonly #child: ChildProcess;
  readonly #fd: number;
  #ended = false;

  private constructor(child: ChildProcess, path: string) {
    this.#child = child;
    this.#fd = openSync(path, "w");
    child.stdout?.on("data", (chunk: Buffer) => {
      writeSync(this.#fd, chunk);
      for (const wake of this.#wakes) if (wake.writableLength === 0) wake.write(WAKE);
    });
    child.once("close", () => this.#end());
    child.once("error", () => this.#end());
  }

  static open(
    program: string,
    args: readonly string[],
    options: { cwd?: string; env?: NodeJS.ProcessEnv; requests?: boolean },
    path: string,
  ): LogTail {
    const { requests = false, ...spawned } = options;
    const child = spawn(program, args, {
      ...spawned,
      stdio: [requests ? "pipe" : "ignore", "pipe", "inherit"],
    });
    return new LogTail(child, path);
  }

  get requests(): Writable | null {
    return this.#child.stdin;
  }

  get pid(): number | undefined {
    return this.#child.pid;
  }

  attach(wake: Writable): void {
    wake.on("error", () => this.#wakes.delete(wake));
    if (this.#ended) wake.end();
    else this.#wakes.add(wake);
  }

  detach(wake: Writable): void {
    this.#wakes.delete(wake);
  }

  async close(): Promise<void> {
    if (!this.#ended) {
      const closed = new Promise<void>((done) => this.#child.once("close", () => done()));
      this.#child.kill();
      await closed;
    }
  }

  #end(): void {
    if (this.#ended) return;
    this.#ended = true;
    closeSync(this.#fd);
    for (const wake of this.#wakes) wake.end();
    this.#wakes.clear();
  }
}
