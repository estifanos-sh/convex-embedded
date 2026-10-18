import { Op } from "../context/port";
import type { Globals } from "./globals";

/** Convex's environment variable names (`common/src/types/environment_variables.rs`). */
const NAME = /^[a-zA-Z_]+[a-zA-Z0-9_]*$/;
const LONGEST = 256;

/**
 * `process` (`udf-runtime/src/setup.ts` `setupMisc`): an object whose one key is `env`, a proxy
 * that reads each string key as an environment variable through the port's synchronous
 * `Op.environment` when it is asked for, and refuses a name Convex refuses with Convex's text.
 */
export class Process {
  constructor(readonly globals: Globals) {}

  install(): void {
    const env = new Proxy(
      {},
      {
        get: (target, key, receiver) => {
          if (typeof key !== "string") return Reflect.get(target, key, receiver);
          const value = this.variable(key);
          if (value !== null) return value;
          // Libraries look for `undefined`; `inspect` is what `console` prints the proxy through.
          return key === "inspect" ? () => "[process.env]" : undefined;
        },
      },
    );
    Object.assign(globalThis, { process: { env } });
  }

  private variable(name: string): string | null {
    if (!NAME.test(name)) {
      throw new Error(
        `The environment variable name ${name} is invalid. Environment variable names must begin with a letter and may only include characters a-z, A-Z, 0-9, and underscores.`,
      );
    }
    if (name.length > LONGEST) {
      throw new Error(
        `The environment variable name ${name} is too long. Environment variable names must be less than ${LONGEST}.`,
      );
    }
    const value = this.globals.port.sync(Op.environment, { name });
    return typeof value === "string" ? value : null;
  }
}
