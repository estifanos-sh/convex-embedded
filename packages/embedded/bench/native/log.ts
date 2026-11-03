import type { ChildProcess } from "node:child_process";
import { createInterface } from "node:readline";

/** The prefix of every line the app logs (`run.ts` `MARK`, which imports React Native). */
const MARK = "convex-embedded-diagnostics";
// A hang guard, deciding no outcome: the app logs a line per workload and the slowest takes
// minutes, so this long a silence is an app that died, never started its JavaScript, or hung.
const SILENCE_MS = 15 * 60_000;
const FIRST_MS = 120_000;

export interface Logged {
  rows: Array<Record<string, unknown>>;
  errors: string[];
  /** Every other marked line, such as the reconnect check's steps (`step {json}`). */
  steps: string[];
}

/**
 * The rows and workload errors one device's log stream carries until the app logs `done`. Each
 * line is reduced to its message by `message` (`undefined` skips it); a message `crash` matches
 * ends the run as the app's death.
 */
export class Log {
  readonly #device: string;
  readonly #message: (line: string) => string | undefined;
  readonly #crash: (line: string) => boolean;

  constructor(
    device: string,
    message: (line: string) => string | undefined,
    crash: (line: string) => boolean = () => false,
  ) {
    this.#device = device;
    this.#message = message;
    this.#crash = crash;
  }

  read(stream: ChildProcess): Promise<Logged> {
    const logged: Logged = { rows: [], errors: [], steps: [] };
    const out = stream.stdout;
    if (out === null) return Promise.reject(new Error("the device's log is not piped"));
    return new Promise((resolve, reject) => {
      const lines = createInterface({ input: out });
      let settled = false;
      let guard: ReturnType<typeof setTimeout> | undefined;
      // Closing the reader emits `close` synchronously, which must not settle the run again.
      const end = (error?: Error): void => {
        if (settled) return;
        settled = true;
        clearTimeout(guard);
        if (error === undefined) resolve(logged);
        else reject(error);
        lines.close();
      };
      // The reader takes each chunk before this listener does, so the chunk that ends the run
      // reaches it settled, and arming the guard then would hold the process for its whole span.
      const arm = (): void => {
        if (settled) return;
        clearTimeout(guard);
        guard = setTimeout(() => end(this.#silent(logged)), SILENCE_MS);
      };
      arm();
      out.on("data", arm);
      lines.on("line", (line) => {
        if (this.#crash(line)) return end(new Error(`the diagnostics app crashed: ${line}`));
        const message = this.#message(line);
        if (message === undefined || !message.includes(MARK)) return;
        const text = message.slice(message.indexOf(MARK) + MARK.length).trim();
        if (text === "done") return end();
        if (text.startsWith("error")) logged.errors.push(text.slice("error".length).trim());
        else if (text.startsWith("{")) logged.rows.push(JSON.parse(text));
        else {
          logged.steps.push(text);
          console.log(`${this.#device}: ${text}`);
        }
      });
      lines.on("close", () => end(new Error("the device's log ended first")));
    });
  }

  first<T>(stream: ChildProcess, read: (message: string) => T | undefined): Promise<T> {
    const out = stream.stdout;
    if (out === null) return Promise.reject(new Error("the device's log is not piped"));
    return new Promise((resolve, reject) => {
      const lines = createInterface({ input: out });
      let settled = false;
      const end = (value: { found: T } | { error: Error }): void => {
        if (settled) return;
        settled = true;
        clearTimeout(guard);
        if ("found" in value) resolve(value.found);
        else reject(value.error);
        lines.close();
      };
      const guard = setTimeout(
        () => end({ error: new Error(`${this.#device} logged no launch line in ${FIRST_MS} ms`) }),
        FIRST_MS,
      );
      lines.on("line", (line) => {
        if (this.#crash(line)) return end({ error: new Error(`the app crashed: ${line}`) });
        const message = this.#message(line);
        try {
          const found = message === undefined ? undefined : read(message);
          if (found !== undefined) end({ found });
        } catch (error) {
          end({ error: error instanceof Error ? error : new Error(String(error)) });
        }
      });
      lines.on("close", () => end({ error: new Error("the device's log ended first") }));
    });
  }

  #silent(logged: Logged): Error {
    const last = logged.rows.at(-1)?.workload;
    const awaited =
      logged.rows.length === 0 && logged.errors.length === 0
        ? "the app's first diagnostics line (its JavaScript never ran a workload)"
        : `the app's next diagnostics line after ${typeof last === "string" ? last : "a workload error"}`;
    return new Error(
      `${this.#device} logged nothing for ${SILENCE_MS / 60_000} minutes while the run waited for ${awaited}`,
    );
  }
}
