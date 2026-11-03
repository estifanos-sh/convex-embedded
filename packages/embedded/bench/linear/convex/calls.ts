/**
 * Bench-only: each call a deployment mutation makes into a component as a line of its function
 * log, so the `edited` check counts a push's component calls (Convex logs a nested query or
 * mutation as no completion of its own). Only a mutation's or action's, told by the syscall behind
 * `ctx.meta.getRequestMetadata`, which `MutationMeta` and `ActionMeta` document and `QueryMeta`
 * omits: a query's log lines ride in every answer it sends, which the checks measuring answer
 * bytes would count against plain Convex. Only component calls: Convex keeps a run's first 256 log
 * lines, whose limit warnings the checks under the line read. On a device, whose `Convex` refuses
 * every read, and outside a Convex runtime, nothing is installed.
 */
export class Calls {
  static readonly MARK = "embedded-bench-call";
  static readonly COMPONENT = "_reference/childComponent/";

  static install(this: void): void {
    let syscalls: unknown;
    let raw: unknown;
    try {
      syscalls = Reflect.get(globalThis, "Convex");
      raw =
        typeof syscalls === "object" && syscalls !== null
          ? Reflect.get(syscalls, "asyncSyscall")
          : undefined;
    } catch {
      return;
    }
    if (typeof syscalls !== "object" || syscalls === null || typeof raw !== "function") return;
    if (Reflect.get(syscalls, Calls.MARK) === true) return;
    const mutating = async (): Promise<boolean> => {
      try {
        await Reflect.apply(raw, syscalls, ["1.0/getRequestMetadata", "{}"]);
        return true;
      } catch {
        return false;
      }
    };
    const call = async (op: unknown, arg: unknown): Promise<unknown> => {
      if (op === "1.0/runUdf" && typeof arg === "string") {
        const called: unknown = JSON.parse(arg);
        const kind =
          typeof called === "object" && called !== null
            ? Reflect.get(called, "udfType")
            : undefined;
        const target =
          typeof called === "object" && called !== null
            ? (Reflect.get(called, "reference") ?? Reflect.get(called, "name"))
            : undefined;
        if (typeof target === "string" && target.startsWith(Calls.COMPONENT)) {
          if (await mutating()) console.log(Calls.MARK, kind, target);
        }
      }
      return Reflect.apply(raw, syscalls, [op, arg]);
    };
    Reflect.set(syscalls, "asyncSyscall", call);
    Reflect.set(syscalls, Calls.MARK, true);
  }
}

Calls.install();
