import { existsSync, readFileSync, watch } from "node:fs";

import { record } from "../src/lib/record";

/** The function log's completions; one watcher open from the start sees a line that lands as a mark returns. */
export class Marks {
  readonly #waiting = new Set<() => void>();

  constructor(private readonly log: string) {
    watch(log, () => {
      for (const check of this.#waiting) check();
    });
  }

  lines(): Record<string, unknown>[] {
    return (existsSync(this.log) ? readFileSync(this.log, "utf8").split("\n") : []).flatMap(
      (line) => {
        try {
          const event = record(JSON.parse(line));
          return event?.kind === "Completion" ? [event] : [];
        } catch {
          return [];
        }
      },
    );
  }

  count(): number {
    return this.lines().filter((event) => event.identifier === "sequencer:mark").length;
  }

  async after(before: number): Promise<void> {
    await new Promise<void>((resolve) => {
      const check = () => {
        if (this.count() === before) return;
        this.#waiting.delete(check);
        resolve();
      };
      this.#waiting.add(check);
      check();
    });
  }
}
