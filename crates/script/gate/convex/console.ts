// `console` as Convex's runtime defines it (`udf-runtime/src/02_console.ts`): its shape, each
// argument formatted by `object-inspect`, the level of each method's line, the timers' lines, the
// trace's, and the length a line is cut to.
import { actionGeneric, queryGeneric } from "convex/server";

import { answer, each, query } from "./lib.ts";

const described = (target: object, name: PropertyKey): unknown => {
  const found = Object.getOwnPropertyDescriptor(target, name);
  if (found === undefined) return "absent";
  return [
    found.enumerable,
    found.configurable,
    found.writable ?? "accessor",
    typeof (found.value ?? found.get),
  ];
};

export const shape = query(() => {
  const methods = Object.keys(console).map((name) => {
    const method: unknown = Reflect.get(console, name);
    return typeof method === "function"
      ? [name, method.name, method.length]
      : [name, typeof method];
  });
  const prototype: unknown = Object.getPrototypeOf(console);
  return [
    described(globalThis, "console"),
    methods,
    Object.prototype.toString.call(console),
    described(console, Symbol.toStringTag),
    prototype === Object.prototype,
    typeof prototype === "object" &&
      prototype !== null &&
      Object.getPrototypeOf(prototype) === Object.prototype,
    typeof prototype === "object" && prototype !== null
      ? Object.getOwnPropertyNames(prototype)
      : [],
    Object.getOwnPropertySymbols(console).map(String),
    Object.keys(globalThis).includes("console"),
  ];
});

export const levels = queryGeneric({
  args: {},
  handler: async () => {
    console.log("log");
    console.info("info");
    console.warn("warn");
    console.error("error");
    console.debug("debug");
    console.log();
    console.info();
    console.log("");
    console.log("a", "b", "", "c");
    return answer(null);
  },
});

export const primitives = queryGeneric({
  args: {},
  handler: async () => {
    console.log("it's", 'say "hi"', "back\\slash", "new\nline", "tab\t", "\u0007", "é", "😀");
    console.log(0, -0, 1.5, -2, NaN, Infinity, -Infinity, 1e21, 1e-7, 2 ** 53);
    console.log(10n, -3n, true, false, null, undefined);
    console.log(Symbol("s"), Symbol(), Symbol.iterator, Symbol.for("f"));
    console.log(Object(1), Object("s"), Object(true), Object(2n), Object(Symbol("b")));
    return answer(null);
  },
});

export const objects = queryGeneric({
  args: {},
  handler: async () => {
    console.log({}, [], { a: 1 }, [1, "two", [3]], {
      "a-b": 1,
      2: "x",
      c: { d: { e: { f: { g: { h: 1 } } } } },
    });
    // eslint-disable-next-line no-sparse-arrays
    console.log([1, , 3], [, , ,], Object.assign([1, 2], { extra: true }));
    console.log(Object.create(null), Object.assign(Object.create(null), { a: 1 }));
    console.log(
      { [Symbol("k")]: 1, s: Symbol("v") },
      {
        get g() {
          return 1;
        },
        set s(_: unknown) {},
      },
    );
    const cycle: Record<string, unknown> = { name: "cycle" };
    cycle.self = cycle;
    console.log(cycle, [cycle]);
    class Point {
      constructor(
        readonly x: number,
        readonly y: number,
      ) {}
    }
    console.log(new Point(1, 2), Point, class {}, Object.create(Point.prototype));
    console.log({ [Symbol.toStringTag]: "Tagged", a: 1 });
    console.log({ inspect: () => "custom inspect" }, { inspect: 1 });
    return answer(null);
  },
});

export const builtins = queryGeneric({
  args: {},
  handler: async () => {
    console.log(
      new Map<unknown, unknown>([
        ["k", { v: [1] }],
        [{ o: 1 }, "x"],
      ]),
      new Set(["a", [1]]),
      new Map(),
      new Set(),
    );
    console.log(new WeakMap(), new WeakSet(), Promise.resolve(1));
    console.log(new Date(0), new Date(NaN), /re+g/gi, new RegExp("a/b"));
    console.log(
      function named() {},
      () => {},
      async function asyncNamed() {},
      function* gen() {},
    );
    console.log(
      Math.max,
      Object.assign(function withProps() {}, { p: 1 }),
    );
    console.log(
      new Uint8Array([1, 2, 3]),
      new Float64Array(2),
      new ArrayBuffer(4),
      new DataView(new ArrayBuffer(2)),
    );
    console.log(
      new Error("plain"),
      new TypeError("typed"),
      new RangeError("ranged", { cause: "why" }),
    );
    const tagged = Object.assign(new Error("with props"), { code: 7 });
    console.log(tagged, [new Error("in array")], { e: new Error("in object") });
    return answer(null);
  },
});

export const platform = queryGeneric({
  args: {},
  handler: async () => {
    console.log(process.env, process);
    console.log(typeof structuredClone);
    console.log(new WeakRef({}), new FinalizationRegistry(() => {}));
    return answer(null);
  },
});

export const substitution = queryGeneric({
  args: {},
  handler: async () => {
    console.log(
      "%s and %d and %i and %f and %o and %O and %j and %c %%",
      "s",
      1,
      2,
      3,
      { o: 1 },
      { O: 2 },
      4,
      "css",
    );
    console.log("%s");
    return answer(null);
  },
});

export const longStrings = queryGeneric({
  args: {},
  handler: async () => {
    console.log("x".repeat(40_000));
    console.log(["y".repeat(32_770)]);
    return answer(null);
  },
});

export const longLine = queryGeneric({
  args: {},
  handler: async () => {
    console.log("a".repeat(20_000), "b".repeat(20_000));
    console.log("é".repeat(20_000));
    console.warn("😀".repeat(9_000));
    return answer(null);
  },
});

export const manyLines = queryGeneric({
  args: {},
  handler: async () => {
    for (let i = 0; i < 300; i += 1) console.log(i);
    return answer(null);
  },
});

export const manyLinesInAction = actionGeneric({
  args: {},
  handler: async () => {
    for (let i = 0; i < 300; i += 1) console.info(i);
    return answer(null);
  },
});

/** A console method called with any arguments, as an application's untyped code calls it. */
const call = (name: string, ...args: unknown[]): unknown =>
  Reflect.apply(Reflect.get(console, name), console, args);

export const timers = queryGeneric({
  args: {},
  handler: async () => {
    call("time");
    call("time");
    call("timeLog", "timers missing");
    call("timeLog", "timers missing", "extra", { a: 1 });
    call("timeEnd", "timers missing");
    call("time", "timers null");
    call("time", null);
    call("time", "null");
    call("time", 7);
    call("time", "7");
    call("time", {});
    call("time", "[object Object]");
    call("time", undefined);
    call("time", "timers é 😀");
    call("time", "timers é 😀");
    return answer(null);
  },
});

export const timerLabels = query(() =>
  each([
    () => call("time", Symbol("timerLabels")),
    () => call("time", Symbol("timerLabels")),
    () => call("time", { toString: () => "timerLabels custom" }),
    () => call("time", "timerLabels custom"),
    () =>
      call("time", {
        toString: () => {
          throw new RangeError("no string");
        },
      }),
    () => call("time", Object.create(null)),
    () => call("timeLog", Symbol("timerLabels missing"), Symbol("arg")),
    () => call("timeEnd", 10n),
  ]),
);

export const trace = queryGeneric({
  args: {},
  handler: async () => {
    const limit = Error.stackTraceLimit;
    Error.stackTraceLimit = 0;
    try {
      console.trace();
      console.trace("traced", 1, { a: [2] });
    } finally {
      Error.stackTraceLimit = limit;
    }
    return answer(null);
  },
});

export const methodsDetached = queryGeneric({
  args: {},
  handler: async () => {
    const { log, warn } = console;
    log("detached");
    warn.call(undefined, "unbound");
    Reflect.apply(console.error, null, ["applied", 1]);
    return answer(null);
  },
});

export const replaced = queryGeneric({
  args: {},
  handler: async () => {
    const original = console.log;
    const lines: unknown[] = [];
    console.log = (...args: unknown[]) => {
      lines.push(args);
    };
    console.log("captured", 1);
    console.log = original;
    console.log("restored");
    return answer(lines);
  },
});

export const throwingInspect = queryGeneric({
  args: {},
  handler: async () => {
    const results = [];
    try {
      console.log({
        get boom() {
          throw new Error("getter threw");
        },
      });
      results.push("logged");
    } catch (error) {
      results.push(String(error));
    }
    try {
      console.log(
        new Proxy(
          {},
          {
            ownKeys() {
              throw new TypeError("ownKeys threw");
            },
          },
        ),
      );
      results.push("logged");
    } catch (error) {
      results.push(String(error));
    }
    return answer(results);
  },
});
