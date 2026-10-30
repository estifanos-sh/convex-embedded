import type { Globals } from "./globals";
import type { Handles } from "../../../../../docs/spec/errors/unsupported.yaml";

/** `Convex`, whose every read throws before `performAsyncSyscall` rewraps it: {@link Handles}. */
export class Syscalls {
  constructor(readonly globals: Globals) {}

  install(): void {
    const refuse = (): never => {
      throw Object.assign(
        new Error(
          "createFunctionHandle and log.audit answer on the deployment, which holds the functions a handle names and the audit log: call them in a function the deployment runs.",
        ),
        { name: "ConvexEmbeddedError", code: "EMBEDDED_UNSUPPORTED" },
      );
    };
    const syscalls = {};
    for (const name of ["syscall", "asyncSyscall", "jsSyscall"]) {
      Object.defineProperty(syscalls, name, { get: refuse, enumerable: true });
    }
    Object.defineProperty(globalThis, "Convex", {
      value: syscalls,
      writable: true,
      configurable: true,
    });
  }
}
