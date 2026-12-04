import { closeSync, openSync, readSync, statSync } from "node:fs";

import type { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { record } from "../src/lib/record";
import { Paced } from "./paced";

const mark = makeFunctionReference<"mutation">("sequencer:mark");

export class LogEnded extends Error {
  constructor() {
    super("the function log ended before the completion a check waits for");
  }
}

/**
 * The function log's completions, read on the wake `LogTail` sends; its end fails the wait. The
 * wakes are read only while a wait is pending: the log tail holds their pipe open past the check's
 * end, and a pipe being read holds the process, so a check that returned would never exit.
 */
export class Marks {
  readonly #waiting = new Set<{ check: () => void; fail: (error: Error) => void }>();
  #ended = false;
  #listening = false;
  readonly #events: Record<string, unknown>[] = [];
  readonly #marked: number[] = [];
  #read = 0;
  #partial = "";

  readonly #woken = () => {
    for (const { check } of this.#waiting) check();
  };
  readonly #ending = () => {
    this.#ended = true;
    for (const { check } of this.#waiting) check();
    for (const { fail } of this.#waiting) fail(new LogEnded());
    this.#waiting.clear();
    this.#listen();
  };

  constructor(private readonly log: string) {}

  #listen(): void {
    const waiting = this.#waiting.size > 0;
    // A paused pipe still reads its end, and emits it to no listener.
    if (waiting && process.stdin.readableEnded) {
      this.#ending();
      return;
    }
    if (waiting === this.#listening) return;
    this.#listening = waiting;
    if (waiting) {
      process.stdin.on("data", this.#woken);
      process.stdin.on("end", this.#ending);
      process.stdin.ref();
      process.stdin.resume();
    } else {
      process.stdin.off("data", this.#woken);
      process.stdin.off("end", this.#ending);
      process.stdin.pause();
      process.stdin.unref();
    }
  }

  /** The completions from `since` on. */
  lines(since = 0): Record<string, unknown>[] {
    this.#take();
    return this.#events.filter((event) => Number(event.timestamp) >= since);
  }

  count(): number {
    this.#take();
    return this.#marked.length;
  }

  #take(): void {
    const size = statSync(this.log).size;
    if (size > this.#read) {
      const fresh = Buffer.alloc(size - this.#read);
      const file = openSync(this.log, "r");
      readSync(file, fresh, 0, fresh.length, this.#read);
      closeSync(file);
      this.#read = size;
      const appended = this.#partial + fresh.toString("utf8");
      const end = appended.lastIndexOf("\n") + 1;
      this.#partial = appended.slice(end);
      for (const line of appended.slice(0, end).split("\n")) {
        try {
          const event = record(JSON.parse(line));
          if (event?.kind !== "Completion") continue;
          this.#events.push(event);
          if (event.identifier === "sequencer:mark") this.#marked.push(Number(event.timestamp));
        } catch {
          continue;
        }
      }
    }
  }

  /** Resolves with the completions from `since` once they satisfy `reached`. */
  async until(
    since: number,
    reached: (events: Record<string, unknown>[]) => boolean,
  ): Promise<Record<string, unknown>[]> {
    return await new Promise((resolve, reject) => {
      const wait = {
        check: () => {
          const events = this.lines(since);
          if (!reached(events)) return;
          this.#waiting.delete(wait);
          this.#listen();
          resolve(events);
        },
        fail: reject,
      };
      this.#waiting.add(wait);
      wait.check();
      if (this.#ended && this.#waiting.has(wait)) {
        this.#waiting.delete(wait);
        reject(new LogEnded());
      }
      this.#listen();
    });
  }

  /** A mark written now, once the log holds it: the deployment's own timestamp of its completion,
   * from which later completions count. A mark right after a check's seeds waits out the
   * deployment's write limit as they do. */
  async fence(hosted: ConvexHttpClient): Promise<number> {
    const before = this.count();
    await new Paced(hosted).mutation(mark, {});
    await this.until(0, () => this.count() > before);
    return this.#marked[before] ?? 0;
  }
}
