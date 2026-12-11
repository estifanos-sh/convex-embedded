import { inspect } from "../chunks";

import type { NativeClock } from "../engine";
import { Op } from "../context/port";
import type { Globals } from "./globals";
import type { Logged } from "../../../../../docs/spec/runtime/shim.yaml";

type Level = "LOG" | "INFO" | "WARN" | "ERROR" | "DEBUG";

/** {@link Logged} */
const LONGEST = 32_768;
const TRUNCATED = " (truncated due to length)";

/** {@link Logged} */
const bytes = (text: string): number => {
  let total = 0;
  for (const point of text) {
    const code = point.codePointAt(0) ?? 0;
    total += code < 0x80 ? 1 : code < 0x800 ? 2 : code < 0x10000 ? 3 : 4;
  }
  return total;
};

/** {@link Logged} */
const prefix = (text: string, room: number): string => {
  let used = 0;
  let end = 0;
  for (const point of text) {
    const size = bytes(point);
    if (used + size > room) break;
    used += size;
    end += point.length;
  }
  return text.slice(0, end);
};

/** {@link Logged} */
const named = (value: unknown): string => (value === undefined ? "default" : text(value));

const text = (value: unknown): string => String(value);

/** {@link Logged} */
export class Console {
  private readonly timers = new Map<string, number>();

  constructor(readonly globals: Globals) {}

  install(): void {
    const clock: NativeClock = this.globals.engine.natives.clock;
    const elapsed = (): number => Math.floor(clock.origin() + clock.now());
    const message = (level: Level, args: unknown[]): void =>
      this.write(level, Console.format(args));
    const trace = (args: unknown[]): void => {
      const stack = new Error().stack;
      const frames = typeof stack === "string" && stack !== "" ? `${stack}\n` : "";
      this.write("LOG", [...Console.format(args), `\n${frames}`]);
    };
    const start = (value: unknown): void => this.start(named(value), elapsed());
    const lap = (value: unknown, args: unknown[], end: boolean): void => {
      const name = named(value);
      const extra = Console.format(args);
      this.lap(name, elapsed(), extra, end);
    };
    const console = {
      debug: function (...args: unknown[]) {
        message("DEBUG", args);
      },
      error: function (...args: unknown[]) {
        message("ERROR", args);
      },
      info: function (...args: unknown[]) {
        message("INFO", args);
      },
      log: function (...args: unknown[]) {
        message("LOG", args);
      },
      warn: function (...args: unknown[]) {
        message("WARN", args);
      },
      trace: function (...args: unknown[]) {
        trace(args);
      },
      time: function (label: unknown) {
        start(label);
      },
      timeLog: function (label: unknown, ...args: unknown[]) {
        lap(label, args, false);
      },
      timeEnd: function (label: unknown) {
        lap(label, [], true);
      },
    };
    // docs/spec/runtime/shim.yaml, Logged; docs/spec/runtime/shim.yaml, Defined
    Object.setPrototypeOf(console, {});
    Object.defineProperty(console, Symbol.toStringTag, {
      value: "console",
      enumerable: false,
      writable: false,
      configurable: true,
    });
    Reflect.deleteProperty(globalThis, "console");
    Object.defineProperty(globalThis, "console", {
      value: console,
      enumerable: false,
      writable: true,
      configurable: true,
    });
  }

  private static format(args: unknown[]): string[] {
    return args.map((arg) =>
      inspect(arg, { maxStringLength: LONGEST, indent: 2, customInspect: true }),
    );
  }

  private start(name: string, at: number): void {
    if (this.timers.has(name)) {
      this.write("WARN", [`Timer '${name}' already exists`]);
    } else {
      this.timers.set(name, at);
    }
  }

  private lap(name: string, at: number, extra: string[], end: boolean): void {
    const started = this.timers.get(name);
    if (started === undefined) {
      this.write("WARN", [`Timer '${name}' does not exist`]);
      return;
    }
    if (end) this.timers.delete(name);
    this.write("INFO", [`${name}: ${at - started}ms`, ...extra]);
  }

  /** {@link Logged} */
  private write(level: Level, messages: string[]): void {
    const total = messages.reduce((sum, text) => sum + bytes(text) + 1, 0) - 1;
    let text: string;
    if (total <= LONGEST) {
      text = messages.join(" ");
    } else {
      const kept: string[] = [];
      let used = 0;
      for (const each of messages) {
        const room = Math.max(LONGEST - used, 0);
        const size = bytes(each);
        if (size <= room) {
          used += size + 1;
          kept.push(each);
        } else {
          kept.push(prefix(each, room));
          break;
        }
      }
      text = `${kept.join(" ")}${TRUNCATED}`;
    }
    this.globals.port.sync(Op.log, { level, text });
  }
}
