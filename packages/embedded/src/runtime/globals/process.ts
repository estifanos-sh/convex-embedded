import { Op } from "../context/port";
import type { Globals } from "./globals";
import type { Environment } from "../../../../../docs/spec/runtime/globals.yaml";

/** {@link Environment} */
const NAME = /^[a-zA-Z_]+[a-zA-Z0-9_]*$/;
const LONGEST = 256;

/** {@link Environment} */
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
          // docs/spec/runtime/globals.yaml, Environment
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
