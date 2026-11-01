import type { BaseConvexClientOptions } from "convex/browser";

import type { Logged } from "../storage/call";
import { getWallTime } from "../lib/time";
import type { Logs } from "../../../../docs/spec/sync/hosted.yaml";

/** Convex's client `Logger`: four methods taking what `console.log` takes. */
export type ConvexLogger = Exclude<NonNullable<BaseConvexClientOptions["logger"]>, boolean>;

/**
 * The client's logger as Convex's client resolves its `logger` and `verbose` options
 * (convex-js `react/client.ts`, `browser/logging.ts`): the application's own, none for `false`,
 * and otherwise the console, with `logVerbose` printing only under `verbose`.
 */
export class Logger implements ConvexLogger {
  private constructor(
    private readonly sink: Console | undefined,
    private readonly verbose: boolean,
  ) {}

  static resolve(options: Pick<BaseConvexClientOptions, "logger" | "verbose">): ConvexLogger {
    const { logger, verbose = false } = options;
    if (typeof logger === "object") return logger;
    return new Logger(logger === false ? undefined : globalThis.console, verbose);
  }

  logVerbose(...args: unknown[]): void {
    if (this.verbose) this.sink?.debug(new Date(getWallTime()).toISOString(), ...args);
  }

  log(...args: unknown[]): void {
    this.sink?.log(...args);
  }

  warn(...args: unknown[]): void {
    this.sink?.warn(...args);
  }

  error(...args: unknown[]): void {
    this.sink?.error(...args);
  }
}

const INFO_COLOR = "color:rgb(0, 145, 255)";
const PREFIX = { query: "Q", mutation: "M", action: "A" } as const;

/** {@link Logs} */
export class Lines {
  static print(logger: ConvexLogger, { function: kind, path, lines }: Logged): void {
    const prefix = `[CONVEX ${PREFIX[kind]}(${path})]`;
    for (const line of lines) {
      const match = line.match(/^\[.*?\] /);
      if (match === null) {
        logger.error(`${prefix} Could not parse console.log`);
        continue;
      }
      logger.log(
        `%c${prefix} [${line.slice(1, match[0].length - 2)}]`,
        INFO_COLOR,
        line.slice(match[0].length),
      );
    }
  }
}
