import { Op } from "../context/port";
import type { Globals } from "./globals";
import type { Rethrown } from "../../../../../docs/spec/errors/codes.yaml";
import type { Handles, Jwt } from "../../../../../docs/spec/errors/unsupported.yaml";

/** {@link Handles} {@link Jwt} {@link Rethrown} */
export class Syscalls {
  /** {@link Rethrown} */
  private readonly Error = Error;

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

  /** {@link Jwt} {@link Rethrown} */
  private async asyncSyscall(op: unknown, json: unknown): Promise<string> {
    try {
      return op === "1.0/signJwt" ? await this.sign(json) : this.refuse();
    } catch (error) {
      throw this.rethrown(error);
    }
  }

  /** {@link Rethrown} */
  private rethrown(error: unknown): unknown {
    if (typeof error !== "object" || error === null || Object.hasOwn(error, "data")) return error;
    const Real = this.Error;
    const run = this.globals.engine.natives.run;
    const Rethrow = function (message: unknown): object {
      Reflect.set(globalThis, "Error", Real);
      const built: object = Reflect.construct(Real, [message]);
      run.carry(error, built);
      return built;
    };
    Object.defineProperty(error, "data", {
      get: (): undefined => {
        Reflect.deleteProperty(error, "data");
        Reflect.set(globalThis, "Error", Rethrow);
        return undefined;
      },
      configurable: true,
    });
    return error;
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
