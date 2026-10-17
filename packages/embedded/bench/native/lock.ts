import { spawn, type ChildProcess } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";

/**
 * An `flock` on `~/.cache/convex-embedded/<name>.lock`, taken through `lockf`, whose child holds it
 * until this process lets go or dies, so the kernel drops a dead holder's lock. The file names its
 * holder, so a waiter is told who holds it.
 */
export class Lock {
  readonly #child: ChildProcess;

  private constructor(child: ChildProcess) {
    this.#child = child;
  }

  static async hold(name: string, label: string, what: string): Promise<Lock> {
    const cache = join(process.env.XDG_CACHE_HOME || join(homedir(), ".cache"), "convex-embedded");
    mkdirSync(cache, { recursive: true });
    const path = join(cache, `${name}.lock`);
    const holder = {
      pid: process.pid,
      lane: process.cwd(),
      command: process.argv.slice(1).join(" "),
      what,
    };
    let child = await Lock.#lockf(path, true);
    if (child === undefined) {
      console.error(`${label}: ${what} waits for ${Lock.#describe(path)}`);
      child = await Lock.#lockf(path, false);
    }
    if (child === undefined) throw new Error(`lockf could not take ${path}`);
    writeFileSync(path, JSON.stringify({ ...holder, since: Date.now() / 1000 }));
    return new Lock(child);
  }

  release(): void {
    this.#child.stdin?.end();
  }

  /** Spawn `lockf` holding `path` until its stdin closes; `undefined` when `now` and it is held. */
  static #lockf(path: string, now: boolean): Promise<ChildProcess | undefined> {
    const child = spawn(
      "lockf",
      ["-k", "-s", ...(now ? ["-t", "0"] : []), path, "sh", "-c", "echo held; exec cat >/dev/null"],
      { stdio: ["pipe", "pipe", "inherit"] },
    );
    return new Promise((resolve, reject) => {
      if (child.stdout === null) return reject(new Error("lockf is not piped"));
      createInterface({ input: child.stdout }).once("line", () => resolve(child));
      child.once("exit", (code) =>
        code === 75 && now ? resolve(undefined) : reject(new Error(`lockf exited ${code}`)),
      );
    });
  }

  static #describe(path: string): string {
    try {
      const holder = JSON.parse(readFileSync(path, "utf8"));
      const held = Math.round(Date.now() / 1000 - Number(holder.since));
      return `${holder.lane} \`${holder.command}\` (pid ${holder.pid}, held ${held}s)`;
    } catch {
      return "a holder that wrote nothing";
    }
  }
}
