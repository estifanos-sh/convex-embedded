import { View } from "../../../src/component/sequenced/view";

/**
 * Bench-only: each call a deployment mutation makes into a component as a line of its function
 * log, with its argument and result JSON lengths (a result of -1 threw) and the part of each the
 * fields' tails are, so the `edited` check counts a push's component calls and the field gates the
 * bytes they carry (Convex logs a nested query or mutation as no completion of its own); a nested
 * call within the application as `RUN`; each with the queries, documents and bytes its transaction
 * read once it returned or threw. Only a mutation's or action's, told by the syscall behind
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
  static readonly SHOWN = "embedded-bench-shown";
  /** A join handed a device record's revision checkpoints, and how many. */
  static readonly HANDED = "embedded-bench-handed";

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

  static #sum(this: void, bytes: unknown): number {
    const encoded = typeof bytes === "object" && bytes !== null ? Reflect.get(bytes, "$bytes") : "";
    if (typeof encoded !== "string") return 0;
    return View.decode(Uint8Array.from(atob(encoded), (c) => c.charCodeAt(0)).buffer).held.reduce(
      (sum, [, counter]) => sum + counter,
      0,
    );
  }

  /** Each tail within `value` as `field=shown/covered/fixed:rows`, the counters its views sum to. */
  static #bounds(this: void, value: unknown, field = "", out: string[] = []): string[] {
    if (typeof value === "string" && /^[[{]/.test(value)) {
      try {
        return Calls.#bounds(JSON.parse(value), field, out);
      } catch {
        return out;
      }
    }
    if (typeof value !== "object" || value === null) return out;
    const own = Reflect.get(value, "field");
    const named = typeof own === "string" ? own : field;
    const shown: unknown = Reflect.get(value, "shown");
    if (shown !== undefined && Reflect.get(value, "covered") !== undefined) {
      const rows: unknown = Reflect.get(value, "rows");
      out.push(
        `${named.slice(-8)}=${Calls.#sum(shown)}/${Calls.#sum(Reflect.get(value, "covered"))}/${Calls.#sum(Reflect.get(value, "fixed"))}:${Array.isArray(rows) ? rows.length : 0}`,
      );
      return out;
    }
    for (const held of Object.values(value)) Calls.#bounds(held, named, out);
    return out;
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
            console.log(
              Calls.mark(target),
              kind,
              target,
              arg.length,
              -1,
              0,
              0,
              ...(await Calls.#spent(raw, syscalls)),
            );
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
            ...(await Calls.#spent(raw, syscalls)),
          );
          if (target.endsWith("replays/hand"))
            console.log(Calls.HANDED, arg.match(/ordinal\\*"\s*:/g)?.length ?? 0);
          const [handed, held] = [Calls.#bounds(called), Calls.#bounds(result)];
          if (target.startsWith(Calls.COMPONENT) && handed.length + held.length > 0)
            console.log(
              Calls.SHOWN,
              target.slice(Calls.COMPONENT.length),
              handed.join(" "),
              "->",
              held.join(" "),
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
