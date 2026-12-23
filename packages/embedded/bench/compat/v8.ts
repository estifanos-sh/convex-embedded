// The gate's V8 replay of an application's functions (`replay.ts`), in a process of its own,
// since the device output's shim replaces the global object's members: `node v8.ts <js dir>
// <runs.json>` loads the modules, runs each recorded step with its recorded arguments, answers
// each port call from QuickJS-ng's trace, and prints one JSON array: each step's answer and the
// first port call where V8 diverged from QuickJS-ng.
import { join } from "node:path";
import { pathToFileURL } from "node:url";

type Kind = "query" | "mutation" | "action";

interface Traced {
  verb: string;
  op: number;
  argument: unknown;
  answer: { value?: unknown; error?: string };
}

const record = (value: unknown): Record<string, unknown> | undefined =>
  typeof value === "object" && value !== null && !Array.isArray(value)
    ? Object.fromEntries(Object.entries(value))
    : undefined;

const canonical = (value: unknown): string =>
  JSON.stringify(value, (_key, inner: unknown) => {
    const fields = record(inner);
    if (fields === undefined) return inner;
    return Object.fromEntries(
      Object.entries(fields).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0)),
    );
  });

/** A Convex value as Convex JSON, as the bench gate prints QuickJS-ng's: `$integer`, `$bytes`, `$float`. */
export const json = (value: unknown): unknown => {
  if (typeof value === "bigint") {
    const bytes = Buffer.alloc(8);
    bytes.writeBigInt64LE(value);
    return { $integer: bytes.toString("base64") };
  }
  if (value instanceof ArrayBuffer) return { $bytes: Buffer.from(value).toString("base64") };
  if (typeof value === "number" && (!Number.isFinite(value) || Object.is(value, -0))) {
    const bytes = Buffer.alloc(8);
    bytes.writeDoubleLE(value);
    return { $float: bytes.toString("base64") };
  }
  if (Array.isArray(value)) return value.map(json);
  const fields = record(value);
  if (fields !== undefined) {
    const out: Record<string, unknown> = {};
    for (const [key, inner] of Object.entries(fields))
      if (inner !== undefined) out[key] = json(inner);
    return out;
  }
  return value === undefined ? null : value;
};

/** Convex JSON back to the value a port answer built: the inverse of `json`. */
const value_ = (encoded: unknown): unknown => {
  if (Array.isArray(encoded)) return encoded.map(value_);
  const fields = record(encoded);
  if (fields === undefined) return encoded;
  if (typeof fields.$integer === "string")
    return Buffer.from(fields.$integer, "base64").readBigInt64LE();
  if (typeof fields.$bytes === "string") {
    const bytes = Buffer.from(fields.$bytes, "base64");
    return bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.length);
  }
  if (typeof fields.$float === "string") return Buffer.from(fields.$float, "base64").readDoubleLE();
  const out: Record<string, unknown> = {};
  for (const [key, inner] of Object.entries(fields)) out[key] = value_(inner);
  return out;
};

/**
 * The port in V8: each call checked against the next one QuickJS-ng's run made, and answered
 * with its answer. A read's or a write's promise settles after every microtask queued before it,
 * in one batch, as the engine settles them.
 */
class Replay {
  private trace: Traced[] = [];
  private at = 0;
  private batch: Array<() => void> = [];
  kind: Kind = "query";
  diverged: string | undefined;

  start(trace: Traced[], kind: Kind): void {
    this.trace = trace;
    this.at = 0;
    this.kind = kind;
    this.diverged = undefined;
  }

  private answer(verb: string, op: number, argument: unknown): { value?: unknown; error?: string } {
    const expected = this.trace[this.at];
    this.at += 1;
    const made = canonical(json(argument));
    if (
      this.diverged === undefined &&
      (expected === undefined ||
        expected.op !== op ||
        canonical(expected.argument) !== made ||
        (expected.verb === "write") !== (verb === "write"))
    ) {
      this.diverged = `call ${this.at}: V8 ${verb} ${op} ${made}; QuickJS ${
        expected === undefined
          ? "nothing"
          : `${expected.verb} ${expected.op} ${canonical(expected.argument)}`
      }`;
    }
    return expected?.answer ?? { error: "QuickJS made no such call" };
  }

  sync(verb: string, op: number, argument: unknown): unknown {
    const answer = this.answer(verb, op, argument);
    if (answer.error !== undefined) throw new Error(answer.error);
    return value_(answer.value);
  }

  deferred(verb: string, op: number, argument: unknown): Promise<unknown> {
    const answer = this.answer(verb, op, argument);
    return new Promise((resolve, reject) => {
      if (this.batch.length === 0) setImmediate(() => this.flush());
      this.batch.push(() =>
        answer.error !== undefined
          ? reject(new Error(answer.error))
          : resolve(value_(answer.value)),
      );
    });
  }

  private flush(): void {
    const batch = this.batch;
    this.batch = [];
    for (const settle of batch) settle();
  }
}

/** The text natives as Node's own encoders compute them, for the replay's V8. */
const nodeText = (): Record<string, unknown> => {
  const NodeEncoder = TextEncoder;
  const NodeDecoder = TextDecoder;
  return {
    encode: (text: string) => new NodeEncoder().encode(text),
    into: (text: string, space: number) => {
      const out = new Uint8Array(space);
      const { read, written } = new NodeEncoder().encodeInto(text, out);
      return { read, written, bytes: out.subarray(0, written) };
    },
    label: (label: string) => {
      try {
        return new NodeDecoder(label).encoding;
      } catch {
        return null;
      }
    },
    decode: (bytes: Uint8Array, encoding: string, fatal: boolean, ignoreBOM: boolean) =>
      new NodeDecoder(encoding, { fatal, ignoreBOM }).decode(bytes),
    decoder: (encoding: string, fatal: boolean, ignoreBOM: boolean) =>
      new NodeDecoder(encoding, { fatal, ignoreBOM }),
    stream: (bytes: Uint8Array, decoder: TextDecoder, stream: boolean) =>
      decoder.decode(bytes, { stream }),
    atob: (encoded: string) => {
      try {
        return { decoded: atob(encoded) };
      } catch (error) {
        return { error: String(error) };
      }
    },
    btoa: (text: string) => {
      try {
        return { encoded: btoa(text) };
      } catch (error) {
        return { error: String(error) };
      }
    },
  };
};

/**
 * The engine's globals in Node: the replaying port, and the natives the engine computes for the
 * shim, given as the engine gives them (`crates/runtime/src/engine.rs`, `src/native/`): `Date`
 * and `Math.random` replaced as the engine replaces them (frozen at the run's wall clock; the
 * run's xorshift128+ over its seed), `performance.now()` the run's wall clock less the open's, and the shim's
 * chunks (`chunks`, each module under `shim/` but the root) evaluated before the shim.
 */
const installEngine = (
  port: Replay,
  chunks: Record<string, Record<string, unknown>>,
): { begin(): void } => {
  // The bench gate opens the engine 1234.5 ms before it runs a step (`bench/gate/src/gate.rs`, `OPENED_MS`).
  const opened = 1_792_238_400_000 - 1234.5;
  let wall = opened;
  const seed = Buffer.from("sixteen seed bit");
  let state = [seed.readBigUInt64LE(0), seed.readBigUInt64LE(8)];
  const mask = (1n << 64n) - 1n;
  const next = (): bigint => {
    let [s1, s0] = state as [bigint, bigint];
    state[0] = s0;
    s1 ^= (s1 << 23n) & mask;
    s1 ^= s1 >> 17n;
    s1 ^= s0 ^ (s0 >> 26n);
    state[1] = s1;
    return (s1 + s0) & mask;
  };
  const reseed = (): void => {
    state = [seed.readBigUInt64LE(0), seed.readBigUInt64LE(8)];
  };
  const OriginalDate = Date;
  function FrozenDate(this: unknown, ...args: unknown[]): unknown {
    if (new.target === undefined) return new OriginalDate(wall).toString();
    return args.length === 0 ? new OriginalDate(wall) : Reflect.construct(OriginalDate, args);
  }
  FrozenDate.prototype = OriginalDate.prototype;
  FrozenDate.now = () => Math.trunc(wall);
  FrozenDate.parse = OriginalDate.parse;
  FrozenDate.UTC = OriginalDate.UTC;
  Object.defineProperty(OriginalDate.prototype, "constructor", { value: FrozenDate });
  Object.defineProperty(globalThis, "Date", {
    value: FrozenDate,
    writable: true,
    configurable: true,
  });
  Math.random = () => Number(next() >> 11n) / 2 ** 53;
  const absent = (module: string) =>
    new Proxy(
      {},
      {
        get: (_target, name) => () => {
          throw new Error(`the replay gives V8 no native ${module}.${String(name)}`);
        },
      },
    );
  Object.defineProperty(globalThis, "__port", {
    configurable: true,
    writable: true,
    value: {
      read: (op: number, argument: unknown) => port.deferred("read", op, argument),
      write: (op: number, argument: unknown) => port.deferred("write", op, argument),
      sync: (op: number, argument: unknown) => port.sync("read", op, argument),
      effect: () => Promise.reject(new Error("the replay performs no effect")),
    },
  });
  Object.defineProperty(globalThis, "__native", {
    configurable: true,
    writable: true,
    value: {
      clock: { now: () => wall - opened, origin: () => opened },
      random: {
        bytes: (count: number) => {
          const out = new Uint8Array(count);
          for (let at = 0; at < count; at += 8) {
            const draw = Buffer.alloc(8);
            draw.writeBigUInt64LE(next());
            out.set(draw.subarray(0, Math.min(8, count - at)), at);
          }
          return out.buffer;
        },
        uuid: () => {
          throw new Error("the replay gives V8 no native random.uuid");
        },
      },
      run: { kind: () => port.kind, importing: () => false },
      context: absent("context"),
      text: nodeText(),
      url: absent("url"),
      crypto: absent("crypto"),
      intl: absent("intl"),
      shim: {
        chunk: (name: string) => chunks[name],
        held: (name: string) => chunks[name],
        lazy: (object: object, chunk: string, names: string[]) => {
          for (const name of names) {
            Object.defineProperty(object, name, {
              value: chunks[chunk]?.[name],
              writable: true,
              configurable: true,
            });
          }
        },
      },
      module: {
        evaluate: (file: string) => {
          const exports = modules[file];
          if (exports === undefined) throw new Error(`the device output holds no module ${file}`);
          return exports;
        },
      },
    },
  });
  return {
    begin: () => {
      wall = 1_792_238_400_000;
      reseed();
    },
  };
};

const write = process.stdout.write.bind(process.stdout);
const [js, file] = process.argv.slice(2);
const { readFileSync, readdirSync } = await import("node:fs");
const runs: unknown = JSON.parse(readFileSync(String(file), "utf8"));
const port = new Replay();
const chunks: Record<string, Record<string, unknown>> = {};
for (const module of readdirSync(join(String(js), "shim"))) {
  if (module === "root.js") continue;
  chunks[module.replace(/\.js$/, "")] = {
    ...(await import(pathToFileURL(join(String(js), "shim", module)).href)),
  };
}
const engine = installEngine(port, chunks);
// Node imports no module synchronously, so each application module the entry registers is
// evaluated here, after the shim, for `__native.module.evaluate` to answer.
await import(pathToFileURL(join(String(js), "shim", "root.js")).href);
const modules: Record<string, Record<string, unknown>> = {};
const { readdir } = await import("node:fs/promises");
for (const found of (await readdir(join(String(js), "app"), { recursive: true })).sort()) {
  if (!found.endsWith(".js") || found.startsWith("_deps")) continue;
  const file = `app/${found.split("\\").join("/")}`;
  modules[file] = { ...(await import(pathToFileURL(join(String(js), file)).href)) };
}
await import(pathToFileURL(join(String(js), "entry.js")).href);
const script = record(Reflect.get(globalThis, "__script"));
const run = script?.run;
if (typeof run !== "function") throw new Error("the device output defined no __script.run");
const out: unknown[] = [];
for (const recorded of Array.isArray(runs) ? runs : []) {
  const fields = record(recorded) ?? {};
  const trace = Array.isArray(fields.trace)
    ? fields.trace.map((item) => {
        const call = record(item) ?? {};
        return {
          verb: String(call.verb),
          op: Number(call.op),
          argument: call.argument,
          answer: record(call.answer) ?? {},
        };
      })
    : [];
  const kind = fields.kind === "mutation" || fields.kind === "action" ? fields.kind : "query";
  port.start(trace, kind);
  engine.begin();
  let answer: string;
  try {
    const value: unknown = await Reflect.apply(run, script, [
      String(fields.name),
      value_(fields.args),
    ]);
    answer = canonical({ value: json(value) });
  } catch (error) {
    answer = canonical({
      error: error instanceof Error ? `${error.name}: ${error.message}` : String(error),
    });
  }
  out.push({ answer, ...(port.diverged === undefined ? {} : { diverged: port.diverged }) });
}
write(`${JSON.stringify(out)}\n`);
