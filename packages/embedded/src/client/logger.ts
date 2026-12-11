import type { BaseConvexClientOptions } from "convex/browser";

import { getWallTime } from "../lib/time";
import type { Console } from "../../../../docs/spec/runtime/client.yaml";

/** {@link Console} */
export type ConvexLogger = Exclude<NonNullable<BaseConvexClientOptions["logger"]>, boolean>;

/** {@link Console} */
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
