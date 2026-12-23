import { unreached } from "../lib/error";
import type { Turn } from "./turn";
import type { Deployment } from "../../../../docs/spec/mutations/replay.yaml";
import type { Nested } from "../../../../docs/spec/runtime/meta.yaml";

const HANDLE = "1.0/createFunctionHandle";

/** {@link Deployment} */
const REFUSED: Readonly<Record<string, string>> = {
  [HANDLE]: "createFunctionHandle(), a function the deployment holds",
  "1.0/auditLog": "log.audit(), the deployment's audit log",
};

/** {@link Deployment}, {@link Nested} */
export class Syscalls {
  #held: { syscalls: object; asyncSyscall: unknown } | undefined;

  /** {@link Nested} */
  constructor(private readonly turn?: Turn) {}

  open(): void {
    const syscalls: unknown = Reflect.get(globalThis, "Convex");
    if (typeof syscalls !== "object" || syscalls === null) return;
    const asyncSyscall: unknown = Reflect.get(syscalls, "asyncSyscall");
    if (typeof asyncSyscall !== "function") return;
    this.#held = { syscalls, asyncSyscall };
    Reflect.set(syscalls, "asyncSyscall", async (op: unknown, arg: unknown): Promise<unknown> => {
      const ask = async (): Promise<unknown> =>
        await Reflect.apply(asyncSyscall, syscalls, [op, arg]);
      if (this.turn !== undefined) return await (op === HANDLE ? this.turn.act(ask) : ask());
      const what = typeof op === "string" ? REFUSED[op] : undefined;
      if (what !== undefined) throw unreached(what);
      return await ask();
    });
  }

  close(): void {
    if (this.#held === undefined) return;
    Reflect.set(this.#held.syscalls, "asyncSyscall", this.#held.asyncSyscall);
    this.#held = undefined;
  }
}
