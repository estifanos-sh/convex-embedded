// The engine half of the coverage gate: each row a probe whose answer QuickJS-ng must give as
// Convex's runtime (V8) does. `expect` is the answer, or "v8" for the one Node (V8) gives when
// `node probes/node.mjs` runs the same probe; `plan` is how a row QuickJS-ng does not answer
// natively is covered: a shim in the application's pack (`src/device/shim.ts`), an effect the host
// performs, a patch to the vendored engine (`quickjs/convex-embedded.patch`), or "none", which
// blocks lane Q. A determinism row reads the run's clock and seed, which the harness passes
// as `args`, and answers "ok".
/** A probe's answer as the gate compares it. */
export const answer = (value) => String(JSON.stringify(value));

const row = (group, name, expect, plan, run) => ({ group, name, expect, plan, run });
const v8 = (group, name, run) => row(group, name, "v8", "none", run);
const type = (value) => typeof value;
const global = (name) => globalThis[name];

const hex = (buffer) =>
  Array.from(new Uint8Array(buffer), (byte) => byte.toString(16).padStart(2, "0")).join("");

// `(func (export "add") (param i32 i32) (result i32) local.get 0 local.get 1 i32.add)`
const ADD_WASM = [
  0, 97, 115, 109, 1, 0, 0, 0, 1, 7, 1, 96, 2, 127, 127, 1, 127, 3, 2, 1, 0, 7, 7, 1, 3, 97, 100,
  100, 0, 0, 10, 9, 1, 7, 0, 32, 0, 32, 1, 106, 11,
];

const ticks = async (setup) => {
  const log = [];
  await setup(log);
  for (let i = 0; i < 12; i += 1) await null;
  return log.join(",");
};

class Counter {
  #n = 1;
  static base;
  static {
    Counter.base = 10;
  }
  bump() {
    this.#n += 1;
    return Counter.base + this.#n;
  }
  has(other) {
    return #n in other;
  }
}

export const rows = [
  // Convex's documented globals (https://docs.convex.dev/functions/runtimes).
  row("global", "Blob", '"ab"', "shim", async () => new Blob(["a", "b"]).text()),
  row("global", "Event", '"x"', "shim", async () => new Event("x").type),
  row("global", "EventTarget", "1", "shim", async () => {
    const target = new EventTarget();
    let seen = 0;
    target.addEventListener("x", () => (seen += 1));
    target.dispatchEvent(new Event("x"));
    return seen;
  }),
  row("global", "File", '"f.txt"', "shim", async () => new File(["a"], "f.txt").name),
  row("global", "FormData", '"1"', "shim", async () => {
    const form = new FormData();
    form.append("a", "1");
    return form.get("a");
  }),
  row("global", "Headers", '"1"', "shim", async () => new Headers({ A: "1" }).get("a")),
  row(
    "global",
    "Request",
    '"POST"',
    "shim",
    async () => new Request("https://x.test/a", { method: "POST" }).method,
  ),
  row("global", "Response", '"hi"', "shim", async () => new Response("hi").text()),
  row("global", "fetch", '"function"', "effect", async () => type(global("fetch"))),
  row("global", "TextEncoder", "[195,169,226,130,172]", "shim", async () =>
    Array.from(new TextEncoder().encode("é€")),
  ),
  row("global", "TextDecoder", '"é"', "shim", async () =>
    new TextDecoder().decode(new Uint8Array([0xc3, 0xa9])),
  ),
  row("global", "atob", '"hi"', "shim", async () => atob("aGk=")),
  row("global", "btoa", '"aGk="', "shim", async () => btoa("hi")),
  row("global", "ReadableStream", '"a"', "shim", async () => {
    const stream = new ReadableStream({
      start(controller) {
        controller.enqueue("a");
        controller.close();
      },
    });
    return (await stream.getReader().read()).value;
  }),
  row("global", "ReadableStreamBYOBReader", '"function"', "shim", async () =>
    type(global("ReadableStreamBYOBReader")),
  ),
  row("global", "ReadableStreamDefaultReader", '"function"', "shim", async () =>
    type(global("ReadableStreamDefaultReader")),
  ),
  row("global", "TransformStream", '"function"', "shim", async () =>
    type(global("TransformStream")),
  ),
  row("global", "WritableStream", '"function"', "shim", async () => type(global("WritableStream"))),
  row("global", "WritableStreamDefaultWriter", '"function"', "shim", async () =>
    type(global("WritableStreamDefaultWriter")),
  ),
  row(
    "global",
    "crypto.getRandomValues",
    "8",
    "shim",
    async () => crypto.getRandomValues(new Uint8Array(8)).length,
  ),
  row("global", "crypto.randomUUID", "true", "shim", async () =>
    /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(
      crypto.randomUUID(),
    ),
  ),
  row("global", "CryptoKey", '"function"', "shim", async () => type(global("CryptoKey"))),
  row("global", "SubtleCrypto", '"function"', "shim", async () => type(global("SubtleCrypto"))),
  row(
    "global",
    "crypto.subtle.digest",
    '"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"',
    "shim",
    async () => hex(await crypto.subtle.digest("SHA-256", new TextEncoder().encode("abc"))),
  ),
  row("global", "performance.now()", '"number"', "shim", async () => type(performance.now())),
  row("global", "Performance", '"function"', "shim", async () => type(global("Performance"))),
  row("global", "PerformanceEntry", '"function"', "shim", async () =>
    type(global("PerformanceEntry")),
  ),
  row("global", "PerformanceMark", '"function"', "shim", async () =>
    type(global("PerformanceMark")),
  ),
  row("global", "PerformanceMeasure", '"function"', "shim", async () =>
    type(global("PerformanceMeasure")),
  ),
  row("global", "process.env", '"object"', "shim", async () => type(global("process")?.env)),
  row("global", "AsyncLocalStorage", '"function"', "shim", async () =>
    type(global("AsyncLocalStorage")),
  ),
  row("global", "AsyncResource", '"function"', "shim", async () => type(global("AsyncResource"))),
  row("global", "WebAssembly", "3", "none", async () => {
    const { instance } = await WebAssembly.instantiate(new Uint8Array(ADD_WASM));
    return instance.exports.add(1, 2);
  }),
  row("global", "WebAssembly.Module (imported .wasm)", "3", "none", async () => {
    const module = new WebAssembly.Module(new Uint8Array(ADD_WASM));
    return new WebAssembly.Instance(module, {}).exports.add(1, 2);
  }),
  row("global", "queueMicrotask", '"function"', "shim", async () => type(global("queueMicrotask"))),
  row("global", "structuredClone", '{"a":[1]}', "shim", async () => structuredClone({ a: [1] })),
  row(
    "global",
    "DOMException",
    '"AbortError"',
    "shim",
    async () => new DOMException("m", "AbortError").name,
  ),

  // The language as the bundles use it, answered as V8 answers.
  v8("language", "async arrow, destructured args", async (_ctx, { x = 1 }) => x + 1),
  v8("language", "block scoping", async () => {
    const fs = [];
    for (let i = 0; i < 3; i += 1) fs.push(() => i);
    return fs.map((f) => f());
  }),
  v8("language", "async generators", async () => {
    async function* count() {
      for (let i = 1; i <= 3; i += 1) yield i;
    }
    let sum = 0;
    for await (const n of count()) sum += n;
    return sum;
  }),
  v8("language", "spread and rest", async () => {
    const { a, ...rest } = { a: 1, b: 2, c: 3 };
    return { ...rest, a };
  }),
  v8("language", "optional chaining and nullish", async () => {
    const o = { p: {} };
    let z;
    z ??= 5;
    return [o.p?.q ?? 7, o.p?.q?.toFixed(), z];
  }),
  v8("language", "private fields and static blocks", async () => {
    const c = new Counter();
    return [c.bump(), c.has(c), c.has({})];
  }),
  v8("language", "ES2022 builtins", async () => [
    [1, 2, 3].at(-1),
    Object.hasOwn({ k: 1 }, "k"),
    new Error("x", { cause: "y" }).cause,
  ]),
  v8("language", "ES2023 builtins", async () => {
    const xs = [3, 1, 2];
    return [xs.findLast((x) => x > 1), xs.toSorted(), xs.toReversed(), xs.with(0, 9), xs];
  }),
  v8("language", "ES2024 builtins", async () => {
    const { promise, resolve } = Promise.withResolvers();
    resolve(1);
    return [
      Object.groupBy([1, 2, 3], (x) => (x % 2 ? "odd" : "even")),
      [...Map.groupBy([1, 2], (x) => x > 1).keys()],
      "a\uD800".isWellFormed(),
      await promise,
      await Array.fromAsync([Promise.resolve(1), 2]),
      new ArrayBuffer(8).transfer(4).byteLength,
    ];
  }),
  v8("language", "Set methods", async () => [
    [...new Set([1, 2]).union(new Set([3]))],
    [...new Set([1, 2]).intersection(new Set([2, 3]))],
    new Set([1]).isSubsetOf(new Set([1, 2])),
  ]),
  v8("language", "iterator helpers", async () =>
    [1, 2, 3, 4]
      .values()
      .filter((x) => x % 2 === 0)
      .map((x) => x * 10)
      .toArray(),
  ),
  v8("language", "bigint", async () => String(10n ** 20n + 1n)),
  v8("language", "regexp named groups, lookbehind, flags", async () => {
    const m = /(?<year>\d{4})-(?<month>\d{2})/.exec("2026-10");
    return [
      m.groups.year,
      "ab".replace(/(?<=a)b/, "c"),
      "aXbX".replaceAll("X", "-"),
      /\p{L}+/u.exec("héllo!")[0],
      /[\p{L}--[a-z]]/v.test("é"),
      [..."a1b2".matchAll(/\d/g)].map((x) => x[0]),
    ];
  }),
  v8("language", "Promise combinators", async () => {
    const settled = await Promise.allSettled([Promise.resolve(1), Promise.reject(new Error("no"))]);
    const any = await Promise.any([Promise.reject(new Error("a")), Promise.resolve(2)]);
    const race = await Promise.race([new Promise(() => {}), Promise.resolve(3)]);
    return [settled.map((s) => s.status), any, race];
  }),
  v8("language", "iteration", async () => [
    [1, [2, [3]]].flat(2),
    Object.fromEntries([["k", 1]]),
    Array.from(new Map([["a", 1]]).entries()),
  ]),
  v8("language", "promise resolving functions", async () => {
    let shape;
    await new Promise((resolve, reject) => {
      shape = [resolve.length, resolve.name, Object.getOwnPropertyNames(reject), typeof resolve];
      resolve();
    });
    return shape;
  }),
  row("language", "WeakRef and FinalizationRegistry", "v8", "patch", async () => [
    typeof new WeakRef({}).deref(),
    typeof new FinalizationRegistry(() => {}).register,
  ]),
  v8("language", "generators", async () => {
    function* g() {
      yield* [1, 2];
    }
    return [...g()];
  }),
  v8("language", "Proxy and Reflect", async () => {
    const p = new Proxy({}, { get: (_t, k) => `got ${String(k)}` });
    return [p.x, Reflect.ownKeys({ a: 1, [Symbol.iterator]: 2 }).length];
  }),
  v8("language", "number formatting", async () => [
    String(0.1 + 0.2),
    (1234.5678).toFixed(2),
    (255).toString(16),
    Number("1e21").toString(),
    (1e-7).toString(),
    parseFloat("3.14abc"),
    (123.456).toPrecision(4),
  ]),
  v8("language", "JSON", async () => [
    JSON.stringify({ b: 1, a: [1, "x", null], c: undefined }),
    JSON.parse('{"a":[1,{"b":2}]}').a[1].b,
    JSON.stringify("\u2028\ud800"),
  ]),
  v8("language", "sort stability", async () =>
    [
      { k: 1, v: "a" },
      { k: 0, v: "b" },
      { k: 1, v: "c" },
      { k: 0, v: "d" },
    ]
      .sort((x, y) => x.k - y.k)
      .map((x) => x.v)
      .join(""),
  ),
  v8("language", "Date parsing and ISO", async () => [
    new Date(Date.UTC(2026, 9, 17, 12)).toISOString(),
    Date.parse("2026-10-17T12:00:00Z"),
    Date.parse("2026-10-17"),
    new Date(0).getUTCFullYear(),
  ]),
  v8("language", "String.prototype.normalize", async () => [
    "é".normalize("NFC").length,
    "é".normalize("NFD").length,
  ]),
  v8("language", "localeCompare", async () => ["a".localeCompare("B"), "b".localeCompare("a")]),
  v8("language", "toLocaleString", async () => [
    (1234.5).toLocaleString("en-US"),
    new Date(0).toLocaleDateString("en-US", { timeZone: "UTC" }),
  ]),
  v8("language", "Intl", async () =>
    new Intl.NumberFormat("en-US", { style: "currency", currency: "USD" }).format(12.5),
  ),
  v8("language", "tagged templates", async () => {
    const tag = (strings, ...values) => strings.raw.join("|") + values.join(",");
    return tag`a${1}\n${2}c`;
  }),

  // Microtask and job order, as V8 runs them.
  v8("order", "then, queueMicrotask, await", async () =>
    ticks(async (log) => {
      Promise.resolve().then(() => log.push("then"));
      queueMicrotask(() => log.push("microtask"));
      (async () => {
        await null;
        log.push("await");
      })();
      Promise.resolve()
        .then(() => {})
        .then(() => log.push("then2"));
      log.push("sync");
    }),
  ),
  v8("order", "await a native promise against a thenable", async () =>
    ticks(async (log) => {
      (async () => {
        await Promise.resolve();
        log.push("native");
      })();
      (async () => {
        await { then: (resolve) => resolve() };
        log.push("thenable");
      })();
      (async () => {
        await null;
        log.push("value");
      })();
    }),
  ),
  v8("order", "async return of a promise", async () =>
    ticks(async (log) => {
      (async () => Promise.resolve("returned"))().then((v) => log.push(v));
      Promise.resolve()
        .then(() => log.push("1"))
        .then(() => log.push("2"))
        .then(() => log.push("3"));
    }),
  ),
  v8("order", "Promise.all and rejections", async () =>
    ticks(async (log) => {
      Promise.all([1, Promise.resolve(2)]).then((v) => log.push(`all ${v}`));
      Promise.reject(new Error("r")).catch(() => log.push("caught"));
      Promise.resolve().then(() => log.push("then"));
    }),
  ),
  v8("order", "nested async helpers", async () =>
    ticks(async (log) => {
      const inner = async (name) => {
        await null;
        log.push(`${name} inner`);
        return name;
      };
      const outer = async (name) => {
        const v = await inner(name);
        log.push(`${v} outer`);
      };
      outer("a");
      outer("b");
      log.push("sync");
    }),
  ),

  v8("order", "await a settled promise beside its earlier reactions", async () =>
    ticks(async (log) => {
      const p = Promise.resolve(1);
      p.then(() => log.push("then"));
      (async () => {
        await p;
        log.push("await");
      })();
      p.then(() => log.push("then2"));
    }),
  ),
  v8("order", "await a rejected promise", async () =>
    ticks(async (log) => {
      const rejected = Promise.reject(new Error("x"));
      (async () => {
        try {
          await rejected;
        } catch (e) {
          log.push(`caught ${e.message}`);
        }
      })();
      Promise.resolve().then(() => log.push("then"));
      (async () => {
        await 1;
        log.push("value");
      })();
    }),
  ),
  v8("order", "await a Promise subclass", async () =>
    ticks(async (log) => {
      class Later extends Promise {}
      (async () => {
        await Later.resolve(1);
        log.push("subclass");
      })();
      (async () => {
        await Promise.resolve(1);
        log.push("native");
      })();
    }),
  ),
  v8("order", "await reads constructor once", async () =>
    ticks(async (log) => {
      const p = Promise.resolve(1);
      Object.defineProperty(p, "constructor", {
        get() {
          log.push("constructor");
          return Promise;
        },
      });
      (async () => {
        await p;
        log.push("await");
      })();
      log.push("sync");
    }),
  ),
  v8("order", "await a thenable object and a plain object", async () =>
    ticks(async (log) => {
      (async () => {
        await {
          get then() {
            log.push("then read");
            return undefined;
          },
        };
        log.push("plain");
      })();
      (async () => {
        await null;
        log.push("null");
      })();
    }),
  ),

  // Module loading.
  row("module", "dynamic import()", "[42,true]", "none", async () => {
    const lazy = await import("./lazy.js");
    const again = await import("./lazy.js");
    return [lazy.answer, lazy === again];
  }),
  row("module", "import() of a missing module", '"rejected"', "none", async () =>
    import("./missing.js").then(
      () => "loaded",
      () => "rejected",
    ),
  ),

  // Errors, as V8 shapes them.
  v8("error", "name, message, toString", async () => {
    const e = new TypeError("bad", { cause: 1 });
    return [e.name, e.message, String(e), e.cause, e instanceof Error];
  }),
  row("error", "stack starts with the message", "v8", "shim", async () => {
    const e = new Error("first");
    return e.stack.split("\n")[0];
  }),
  row("error", "stack frame shape", "v8", "shim", async () => {
    function named() {
      return new Error("x").stack.split("\n")[1];
    }
    return /^ {4}at named \(.+:\d+:\d+\)$/.test(named());
  }),
  v8("error", "Error.prepareStackTrace shapes a stack", async () => {
    const previous = Error.prepareStackTrace;
    Error.prepareStackTrace = (error, frames) =>
      [
        `${error.name}: ${error.message}`,
        ...frames.map((frame) => {
          const file = String(frame.getFileName()).replace(/^.*\//, "");
          return `    at ${frame.getFunctionName() ?? "<anonymous>"} (${file}:${frame.getLineNumber()})`;
        }),
      ].join("\n");
    function named() {
      return new Error("shaped").stack;
    }
    try {
      return named().split("\n").slice(0, 2);
    } finally {
      Error.prepareStackTrace = previous;
    }
  }),
  row("error", "a property of null", "v8", "patch", async () => {
    try {
      null.x;
    } catch (e) {
      return [e.name, e.message];
    }
  }),
  row("error", "a call of undefined", "v8", "patch", async () => {
    try {
      const o = {};
      o.f();
    } catch (e) {
      return [e.name, e.message];
    }
  }),
  v8("error", "JSON.parse", async () => {
    try {
      JSON.parse("{");
    } catch (e) {
      return [e.name, e.message];
    }
  }),
  v8("error", "Error.captureStackTrace", async () => {
    const o = {};
    Error.captureStackTrace(o);
    return typeof o.stack;
  }),
  v8("error", "AggregateError", async () => {
    try {
      await Promise.any([Promise.reject(new Error("a"))]);
    } catch (e) {
      return [e.name, e.errors.length];
    }
  }),
  row("error", "custom Error subclass", "v8", "shim", async () => {
    class Refused extends Error {
      constructor(message) {
        super(message);
        this.name = "Refused";
      }
    }
    const e = new Refused("no");
    return [String(e), e instanceof Refused, e.stack.split("\n")[0]];
  }),

  // Determinism: the run's clock and seed, which the engine owns.
  row("determinism", "Date.now() is the run's", '"ok"', "none", async (_ctx, { wall }) =>
    Date.now() === wall ? "ok" : String(Date.now()),
  ),
  row("determinism", "new Date() is the run's", '"ok"', "none", async (_ctx, { wall }) =>
    new Date().getTime() === wall ? "ok" : String(new Date().getTime()),
  ),
  row("determinism", "Date() prints the run's", '"ok"', "none", async (_ctx, { wall }) =>
    Date() === new Date(wall).toString() ? "ok" : Date(),
  ),
  row("determinism", "Date with arguments", '"ok"', "none", async () =>
    new Date(0).getTime() === 0 && new Date(2026, 0).getFullYear() === 2026 ? "ok" : "no",
  ),
  row("determinism", "Date subclasses and instanceof", '"ok"', "none", async (_ctx, { wall }) => {
    class Stamp extends Date {}
    const s = new Stamp();
    return s instanceof Date &&
      s instanceof Stamp &&
      s.getTime() === wall &&
      Date.prototype.constructor === Date &&
      new Date() instanceof Date
      ? "ok"
      : "no";
  }),
  row("determinism", "Date.now() frozen through a run", '"ok"', "none", async () => {
    const first = Date.now();
    for (let i = 0; i < 100_000; i += 1);
    await null;
    return Date.now() === first ? "ok" : "moved";
  }),
  row("determinism", "performance.now() is the run's", '"ok"', "none", async (_ctx, { mono }) =>
    performance.now() === mono ? "ok" : String(performance.now()),
  ),
  row(
    "determinism",
    "Math.random() draws from the run's seed",
    '"ok"',
    "none",
    async (_ctx, { draws }) => {
      const got = [Math.random(), Math.random(), Math.random()];
      if (got.some((x) => !(x >= 0 && x < 1))) return "out of range";
      return draws === undefined
        ? JSON.stringify(got)
        : JSON.stringify(got) === draws
          ? "ok"
          : "no";
    },
  ),
];
