import { hostedError } from "../lib/error";
import type { Deployment } from "../../../../docs/spec/mutations/replay.yaml";

/** {@link Deployment} */
const REFUSED: Readonly<Record<string, string>> = {
  "1.0/createFunctionHandle": "createFunctionHandle(), a function the deployment holds",
  "1.0/auditLog": "log.audit(), the deployment's audit log",
};

/** {@link Deployment} */
export class Syscalls {
  #held: { syscalls: object; asyncSyscall: unknown } | undefined;

  open(): void {
    const syscalls: unknown = Reflect.get(globalThis, "Convex");
    if (typeof syscalls !== "object" || syscalls === null) return;
    const asyncSyscall: unknown = Reflect.get(syscalls, "asyncSyscall");
    if (typeof asyncSyscall !== "function") return;
    this.#held = { syscalls, asyncSyscall };
    Reflect.set(syscalls, "asyncSyscall", async (op: unknown, arg: unknown): Promise<unknown> => {
      const what = typeof op === "string" ? REFUSED[op] : undefined;
      if (what !== undefined)
        throw hostedError("EMBEDDED_UNSUPPORTED", `Replicated functions cannot access ${what}.`);
      return await Reflect.apply(asyncSyscall, syscalls, [op, arg]);
    });
  }

  close(): void {
    if (this.#held === undefined) return;
    Reflect.set(this.#held.syscalls, "asyncSyscall", this.#held.asyncSyscall);
    this.#held = undefined;
  }
}
