/**
 * Bench-only: each call a deployment mutation makes into a component as a line of its function
 * log, with its argument and result JSON lengths (a result of -1 threw) and the part of each the
 * fields' tails are, so the `edited` check counts a push's component calls and the field gates the
 * bytes they carry (Convex logs a nested query or mutation as no completion of its own); a nested
 * call within the application as `RUN`, with the queries, documents and bytes its transaction read
 * so far. Only a mutation's or action's, told by the syscall behind
 * `ctx.meta.getRequestMetadata`, which `MutationMeta` and `ActionMeta` document and `QueryMeta`
 * omits: a query's log lines ride in every answer it sends, which the checks measuring answer
 * bytes would count against plain Convex. Only component calls: Convex keeps a run's first 256 log
 * lines, whose limit warnings the checks under the line read. On a device, whose `Convex` refuses
 * every read, and outside a Convex runtime, nothing is installed.
 */
export class Calls {
  static readonly MARK = "embedded-bench-call";
  static readonly COMPONENT = "_reference/childComponent/";
  static readonly RUN = "embedded-bench-run";

  static mark(this: void, target: string): string {
    return target.startsWith(Calls.COMPONENT) ? Calls.MARK : Calls.RUN;
  }

  /** The JSON length of every `tail` or `tails` within `value`. */
  static #tails(this: void, value: unknown): number {
    if (typeof value === "string" && /^[[{]/.test(value)) {
      let parsed: unknown;
      try {
        parsed = JSON.parse(value);
      } catch {
        return 0;
      }
      return Calls.#tails(parsed);
    }
    if (typeof value !== "object" || value === null) return 0;
    let sum = 0;
    for (const [key, held] of Object.entries(value))
      sum += key === "tail" || key === "tails" ? JSON.stringify(held).length : Calls.#tails(held);
    return sum;
  }

  /** The documents and bytes its transaction has read so far. */
  static async #spent(this: void, raw: unknown, syscalls: unknown): Promise<number[]> {
    if (typeof raw !== "function") return [];
    try {
      const metrics: unknown = JSON.parse(
        String(await Reflect.apply(raw, syscalls, ["1.0/getTransactionMetrics", "{}"])),
      );
      const used = (name: string): number => {
        const held: unknown =
          typeof metrics === "object" && metrics !== null ? Reflect.get(metrics, name) : undefined;
        const value: unknown =
          typeof held === "object" && held !== null ? Reflect.get(held, "used") : undefined;
        return typeof value === "number" ? value : Number(value ?? 0);
      };
      return [used("databaseQueries"), used("documentsRead"), used("bytesRead")];
    } catch {
      return [];
    }
  }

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
        if (typeof target === "string" && (await mutating())) {
          let result: unknown;
          try {
            result = await Reflect.apply(raw, syscalls, [op, arg]);
          } catch (error) {
            console.log(Calls.mark(target), kind, target, arg.length, -1);
            throw error;
          }
          console.log(
            Calls.mark(target),
            kind,
            target,
            arg.length,
            typeof result === "string" ? result.length : 0,
            Calls.#tails(called),
            Calls.#tails(result),
            ...(target.startsWith(Calls.COMPONENT) ? [] : await Calls.#spent(raw, syscalls)),
          );
          return result;
        }
      }
      return Reflect.apply(raw, syscalls, [op, arg]);
    };
    Reflect.set(syscalls, "asyncSyscall", call);
    Reflect.set(syscalls, Calls.MARK, true);
  }
}

Calls.install();
