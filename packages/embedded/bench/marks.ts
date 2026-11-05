import { closeSync, openSync, readSync, statSync, watch, watchFile } from "node:fs";

import type { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { record } from "../src/lib/record";

const mark = makeFunctionReference<"mutation">("sequencer:mark");

/**
 * The function log's completions; one watcher open from the start sees a line that lands as a mark
 * returns, and each change reads only what the log appended.
 */
export class Marks {
  readonly #waiting = new Set<() => void>();
  readonly #events: Record<string, unknown>[] = [];
  #marked = 0;
  #read = 0;
  #partial = "";

  constructor(private readonly log: string) {
    const wake = () => {
      for (const check of this.#waiting) check();
    };
    watch(log, wake);
    // macOS's file events stop arriving for a watched file, and a fence then waits forever.
    watchFile(log, { interval: 1000, persistent: false }, wake);
  }

  /** The completions from `since` on. */
  lines(since = 0): Record<string, unknown>[] {
    this.#take();
    return this.#events.filter((event) => Number(event.timestamp) >= since);
  }

  count(): number {
    this.#take();
    return this.#marked;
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
          if (event.identifier === "sequencer:mark") this.#marked += 1;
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
    return await new Promise((resolve) => {
      const check = () => {
        const events = this.lines(since);
        if (!reached(events)) return;
        this.#waiting.delete(check);
        resolve(events);
      };
      this.#waiting.add(check);
      check();
    });
  }

  /** A mark written now, once the log holds it: the time from which later completions count. */
  async fence(hosted: ConvexHttpClient): Promise<number> {
    const since = Date.now() / 1000;
    const before = this.count();
    await hosted.mutation(mark, {});
    await this.until(since, () => this.count() > before);
    return since;
  }
}
