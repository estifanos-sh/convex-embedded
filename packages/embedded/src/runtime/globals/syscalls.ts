import { Op } from "../context/port";
import type { Globals } from "./globals";
import type { Handles, Jwt } from "../../../../../docs/spec/errors/unsupported.yaml";

/** {@link Handles} {@link Jwt} */
export class Syscalls {
  constructor(readonly globals: Globals) {}

  /** {@link Handles} */
  private refuse(): never {
    return this.globals.engine.natives.run.unsupported(
      "createFunctionHandle and log.audit answer on the deployment, which holds the functions a handle names and the audit log: call them in a function the deployment runs.",
    );
  }

  /** {@link Jwt} */
  private async sign(json: unknown): Promise<string> {
    const parsed: unknown = typeof json === "string" ? JSON.parse(json) : undefined;
    const options: Record<string, unknown> = {};
    if (typeof parsed === "object" && parsed !== null) {
      for (const [key, value] of Object.entries(parsed)) {
        if (key !== "version") options[key] = value;
      }
    }
    return JSON.stringify(await this.globals.port.read(Op.signJwt, options));
  }

  /** {@link Jwt} */
  private async asyncSyscall(op: unknown, json: unknown): Promise<string> {
    return op === "1.0/signJwt" ? await this.sign(json) : this.refuse();
  }

  install(): void {
    const asyncSyscall = async (op: unknown, json: unknown): Promise<string> =>
      await this.asyncSyscall(op, json);
    const syscalls = {};
    for (const name of ["syscall", "asyncSyscall", "jsSyscall"]) {
      Object.defineProperty(syscalls, name, {
        get: (): unknown => (name === "asyncSyscall" ? asyncSyscall : this.refuse()),
        enumerable: true,
      });
    }
    Object.defineProperty(globalThis, "Convex", {
      value: syscalls,
      writable: true,
      configurable: true,
    });
  }
}
