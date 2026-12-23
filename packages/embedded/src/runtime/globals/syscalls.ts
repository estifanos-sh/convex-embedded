import type { JSONValue } from "convex/values";

import { Op } from "../context/port";
import type { Globals } from "./globals";
import type { Syscalls as Refused, Jwt } from "../../../../../docs/spec/errors/unsupported.yaml";
import type { Deployment } from "../../../../../docs/spec/mutations/replay.yaml";

/** {@link Refused} {@link Jwt} {@link Deployment} */
export class Syscalls {
  constructor(readonly globals: Globals) {}

  /** {@link Refused} */
  private refuse(): never {
    return this.globals.engine.natives.run.unsupported(
      "getServiceToken and getServiceUrl answer in an action the deployment runs, which holds its services' credentials.",
    );
  }

  /** {@link Jwt} {@link Deployment} */
  private async read(op: number, json: unknown): Promise<string> {
    const parsed: JSONValue | undefined = typeof json === "string" ? JSON.parse(json) : undefined;
    const options: Record<string, JSONValue> = {};
    if (typeof parsed === "object" && parsed !== null) {
      for (const [key, value] of Object.entries(parsed)) {
        if (key !== "version") options[key] = value;
      }
    }
    return JSON.stringify(await this.globals.port.read(op, options));
  }

  /** {@link Jwt} {@link Deployment} */
  private async asyncSyscall(op: unknown, json: unknown): Promise<string> {
    if (op === "1.0/signJwt") return await this.read(Op.signJwt, json);
    if (op === "1.0/createFunctionHandle") return await this.read(Op.handle, json);
    if (op === "1.0/auditLog") return await this.read(Op.audit, json);
    return this.refuse();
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
