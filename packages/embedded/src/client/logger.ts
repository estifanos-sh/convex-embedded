import type { BaseConvexClientOptions } from "convex/browser";

import { getWallTime } from "../lib/time";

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
