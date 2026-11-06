import { spawn } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import type { ConvexHttpClient } from "convex/browser";

import { LogTail } from "../logtail";
import { LogEnded, Marks } from "../marks";

const FENCES = 500;

/** `FENCES` fences in one checker, then the log child killed mid-fence: {@link LogEnded}. */
export class FenceGate {
  static async run(program: string, script: string): Promise<boolean> {
    const dir = mkdtempSync(join(tmpdir(), "fence-"));
    try {
      const looped = await FenceGate.#trial(program, script, join(dir, "loop.jsonl"), FENCES);
      const killed = await FenceGate.#trial(program, script, join(dir, "kill.jsonl"), 0);
      const lines = readFileSync(join(dir, "loop.jsonl"), "utf8")
        .split("\n")
        .filter((line) => line.includes("sequencer:mark")).length;
      console.log(
        `fence: ${FENCES} fences, checker exit ${looped}, ${lines} completions logged; ` +
          `stand-in killed mid-fence, checker exit ${killed}`,
      );
      return looped === 0 && lines === FENCES && killed === 0;
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  }

  static async #trial(
    program: string,
    script: string,
    log: string,
    fences: number,
  ): Promise<number> {
    const tail = LogTail.open(
      program,
      [...process.execArgv, script, "fence", "emit"],
      { requests: true },
      log,
    );
    const checker = spawn(
      program,
      [
        ...process.execArgv,
        script,
        "fence",
        "check",
        log,
        fences > 0 ? "loop" : "kill",
        String(fences),
      ],
      {
        stdio: ["pipe", "inherit", "inherit", "ipc"],
      },
    );
    if (checker.stdin !== null) tail.attach(checker.stdin);
    checker.on("message", (sent: unknown) => {
      if (sent === "kill" && tail.pid !== undefined) process.kill(tail.pid);
      else tail.requests?.write("\n");
    });
    const code = await new Promise<number>((done) => checker.once("exit", (c) => done(c ?? 1)));
    await tail.close();
    return code;
  }

  static emit(): void {
    process.stdin.setEncoding("utf8");
    process.stdin.on("data", (text: string) => {
      for (let ask = text.split("\n").length - 1; ask > 0; ask -= 1) {
        process.stdout.write(`${JSON.stringify({ kind: "Completion", identifier: "other:f" })}\n`);
        const line = JSON.stringify({
          kind: "Completion",
          identifier: "sequencer:mark",
          timestamp: Date.now() / 1000,
        });
        process.stdout.write(line.slice(0, 20));
        process.stdout.write(`${line.slice(20)}\n`);
      }
    });
  }

  static async check(log: string, mode: string, fences: number): Promise<void> {
    const marks = new Marks(log);
    const hosted = {
      mutation: async (): Promise<void> => {
        process.send?.("mark");
      },
    } as unknown as ConvexHttpClient;
    for (let at = 0; at < fences; at += 1) await marks.fence(hosted);
    if (mode === "loop") process.exit(0);
    const killing = {
      mutation: async (): Promise<void> => {
        process.send?.("kill");
      },
    } as unknown as ConvexHttpClient;
    try {
      await marks.fence(killing);
    } catch (error) {
      process.exit(error instanceof LogEnded ? 0 : 1);
    }
    process.exit(1);
  }
}
