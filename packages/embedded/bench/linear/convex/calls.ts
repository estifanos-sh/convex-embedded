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
  /** Only under `EMBEDDED_BENCH_PULLS=1`: a pull's lines ride in its answer and defeat Convex's dedup. */
  static readonly PULL = "embedded-bench-pull";
  static readonly STEP = "embedded-bench-step";
  /** The records a shared run's transport call carries, logged before it (docs/spec/mutations/replay.yaml, Runs). */
  static readonly RECORDS = "embedded-bench-records";
  static readonly PULLED = "embedded-bench-pulled";
  /** Only under `EMBEDDED_BENCH_STARTS=1`: a line as each nested call starts and as each document, query or identity syscall starts and returns, so the runtime's line stamps time a push's segments. */
  static readonly START = "embedded-bench-start";
  static readonly OP = "embedded-bench-op";
  /** A mutation's `db.get` of an application row, with the documents and bytes it added to its
   * transaction's reads: the T1 gate's V, a record's whole read of its row over its push. */
  static readonly ROW = "embedded-bench-row";
  static readonly #OPS = new Set([
    "1.0/get",
    "1.0/insert",
    "1.0/shallowMerge",
    "1.0/replace",
    "1.0/remove",
    "1.0/getUserIdentity",
    "1.0/queryStreamNext",
    "1.0/queryPage",
  ]);
  /** The nested calls a mutation has running, whose own reads are its transaction's. */
  static #nested = 0;
  static #pulling: { depth: number } | undefined;
  static #raw: unknown;
  static #syscalls: unknown;

  static #hash(this: void, text: string): string {
    let hash = 0x811c9dc5;
    for (let at = 0; at < text.length; at += 1)
      hash = Math.imul(hash ^ text.charCodeAt(at), 0x01000193) >>> 0;
    return hash.toString(16).padStart(8, "0");
  }

  static #flag(this: void, name: string): boolean {
    const host: unknown = Reflect.get(globalThis, "process");
    const env: unknown = typeof host === "object" && host !== null ? Reflect.get(host, "env") : {};
    return typeof env === "object" && env !== null && Reflect.get(env, name) === "1";
  }

  static #pulls(this: void): boolean {
    return Calls.#flag("EMBEDDED_BENCH_PULLS");
  }

  static pull<Query extends object>(this: void, query: Query): Query {
    const inner: unknown = Reflect.get(query, "invokeQuery");
    if (typeof inner !== "function") return query;
    Reflect.set(query, "invokeQuery", async (args: string): Promise<unknown> => {
      if (!Calls.#pulls()) return await Reflect.apply(inner, query, [args]);
      console.log(
        Calls.PULL,
        /"kind":"([a-z]+)"/.exec(args)?.[1] ?? "-",
        Calls.#hash(args),
        args.length,
      );
      Calls.#pulling = { depth: 0 };
      try {
        const answer: unknown = await Reflect.apply(inner, query, [args]);
        const text = typeof answer === "string" ? answer : "";
        console.log(
          Calls.PULLED,
          Calls.#hash(text),
          text.length,
          ...(await Calls.#spent(Calls.#raw, Calls.#syscalls)),
        );
        return answer;
      } finally {
        Calls.#pulling = undefined;
      }
    });
    return query;
  }

  /** The row of a V-gated table a `1.0/get` names: only the `notes` the write workloads type
   * into, so a component's reads never crowd a push's first 256 log lines. */
  static #row(this: void, arg: string): { table: string; id: string } | undefined {
    const parsed: unknown = JSON.parse(arg);
    if (typeof parsed !== "object" || parsed === null) return undefined;
    const table: unknown = Reflect.get(parsed, "table");
    const id: unknown = Reflect.get(parsed, "id");
    return table === "notes" && Reflect.get(parsed, "isSystem") !== true && typeof id === "string"
      ? { table, id }
      : undefined;
  }

  static async #step(this: void, op: string, arg: string): Promise<unknown> {
    const pulling = Calls.#pulling;
    const raw = Calls.#raw;
    if (typeof raw !== "function") return undefined;
    const called: unknown = op === "1.0/runUdf" ? JSON.parse(arg) : undefined;
    const target =
      typeof called === "object" && called !== null
        ? String(Reflect.get(called, "reference") ?? Reflect.get(called, "name"))
        : op;
    const depth = pulling?.depth ?? 0;
    const nested = pulling !== undefined && called !== undefined;
    if (nested) pulling.depth += 1;
    let result: unknown;
    try {
      result = await Reflect.apply(raw, Calls.#syscalls, [op, arg]);
    } finally {
      if (nested) pulling.depth -= 1;
    }
    const text = typeof result === "string" ? result : "";
    console.log(
      Calls.STEP,
      depth,
      target,
      arg.length,
      text.length,
      op === "1.0/getUserIdentity" ? Calls.#hash(text) : "-",
      ...(called === undefined ? [] : await Calls.#spent(Calls.#raw, Calls.#syscalls)),
    );
    return result;
  }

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

  static #stale(this: void, result: unknown): number[] {
    const held = typeof result === "string" ? [...result.matchAll(/"read":(\{[^{}]*\})/g)] : [];
    if (held.length === 0) return [];
    const used = (name: string): number =>
      held.reduce((sum, [, json = "{}"]) => {
        const read: unknown = JSON.parse(json);
        return (
          sum +
          (typeof read === "object" && read !== null ? Number(Reflect.get(read, name) ?? 0) : 0)
        );
      }, 0);
    return [used("databaseQueries"), used("documentsRead")];
  }

  /** A `fields/view` call as `view=<asks>:<answers>`, each field its flags' first letters; a
   * push's check of its held fields (`_settle:checking`) as `view=<h a field>:`. */
  static #viewing(this: void, target: string, called: unknown, result: unknown): string[] {
    const at = (held: unknown, name: string): unknown =>
      typeof held === "object" && held !== null ? Reflect.get(held, name) : undefined;
    if (target.endsWith("_settle:checking")) {
      const pages = at(at(called, "args"), "fields");
      const held = Array.isArray(pages) ? pages.flat() : [];
      return [`view=${held.map(() => "h").join(",")}:`];
    }
    if (!target.endsWith("fields/view")) return [];
    const given = at(called, "args");
    const answered: unknown = typeof result === "string" ? JSON.parse(result) : result;
    const asked = at(given, "fields") ?? [given];
    const answers = at(answered, "fields") ?? [answered];
    const entered = at(given, "entered") === true;
    const asks = (Array.isArray(asked) ? asked : [])
      .map(
        (field: unknown) =>
          `${entered ? "e" : "s"}${at(field, "render") === true ? "r" : ""}${at(field, "holds") === undefined ? "" : "h"}`,
      )
      .join(",");
    const flags = (Array.isArray(answers) ? answers : [])
      .map(
        (field: unknown) =>
          [
            ...["differs", "lagged", "unstated"].filter((name) => at(field, name) === true),
            ...(at(field, "rendered") === undefined ? [] : ["rendered"]),
          ]
            .map((name) => name[0])
            .join("") || "-",
      )
      .join(",");
    return [`view=${asks}:${flags}`];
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
    Calls.#raw = raw;
    Calls.#syscalls = syscalls;
    const call = async (op: unknown, arg: unknown): Promise<unknown> => {
      if (Calls.#pulling !== undefined && typeof op === "string" && typeof arg === "string")
        return await Calls.#step(op, arg);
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
          if (Calls.#flag("EMBEDDED_BENCH_STARTS")) console.log(Calls.START, target, arg.length);
          if (target.endsWith(":embeddedRun"))
            console.log(Calls.RECORDS, arg.split('"functionName"').length - 1);
          let result: unknown;
          Calls.#nested += 1;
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
          } finally {
            Calls.#nested -= 1;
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
            ...Calls.#stale(result),
            ...Calls.#viewing(target, called, result),
            ...(typeof result === "string" && result.includes('"adopted":true') ? ["adopted"] : []),
          );
          return result;
        }
      }
      const read = op === "1.0/get" && typeof arg === "string" ? Calls.#row(arg) : undefined;
      if (read !== undefined && (Calls.#nested > 0 || (await mutating()))) {
        const before = await Calls.#spent(raw, syscalls);
        const done: unknown = await Reflect.apply(raw, syscalls, [op, arg]);
        const after = await Calls.#spent(raw, syscalls);
        console.log(
          Calls.ROW,
          read.table,
          read.id,
          (after[1] ?? 0) - (before[1] ?? 0),
          (after[2] ?? 0) - (before[2] ?? 0),
        );
        return done;
      }
      if (
        typeof op === "string" &&
        Calls.#OPS.has(op) &&
        Calls.#flag("EMBEDDED_BENCH_STARTS") &&
        (await mutating())
      ) {
        console.log(Calls.START, op, typeof arg === "string" ? arg.length : 0);
        const done: unknown = await Reflect.apply(raw, syscalls, [op, arg]);
        console.log(
          Calls.OP,
          op,
          typeof arg === "string" ? arg.length : 0,
          typeof done === "string" ? done.length : 0,
        );
        return done;
      }
      return Reflect.apply(raw, syscalls, [op, arg]);
    };
    Reflect.set(syscalls, "asyncSyscall", call);
    Reflect.set(syscalls, Calls.MARK, true);
  }
}

Calls.install();
