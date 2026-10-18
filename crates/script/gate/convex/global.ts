// The global object's own shape as Convex's runtime leaves it, and its errors' stacks: the
// `[object Window]` tag, the globals QuickJS defines that V8 lacks, `Error.prepareStackTrace`,
// `Error.stackTraceLimit`, and the lines a stack prints (`udf-runtime/src/errors.ts`).
import { each, query } from "./lib.ts";

/** A stack's lines with each location replaced, so bundle positions never decide a row. */
const shape = (stack: string | undefined): string[] =>
  (stack ?? "")
    .split("\n")
    .map((line) =>
      line.replace(/\(.*:\d+:\d+\)$/, "(location)").replace(/at [^ ()]+:\d+:\d+$/, "at location"),
    );

export const tag = query(() => {
  const chain: unknown[] = [];
  for (
    let at: unknown = globalThis;
    typeof at === "object" && at !== null;
    at = Object.getPrototypeOf(at)
  ) {
    chain.push([
      Object.prototype.toString.call(at),
      Object.getOwnPropertySymbols(at).map(String),
      Object.getOwnPropertyDescriptor(at, Symbol.toStringTag)?.value,
    ]);
  }
  return [Object.prototype.toString.call(globalThis), String(globalThis), chain];
});

export const absent = query(() =>
  [
    "InternalError",
    "queueMicrotask",
    "global",
    "window",
    "gc",
    "print",
    "scriptArgs",
    "os",
    "std",
    "bjson",
    "navigator",
    "require",
    "module",
    "exports",
    "__filename",
  ].map((name) => [name, typeof Reflect.get(globalThis, name), name in globalThis]),
);

export const enumerable = query(() =>
  Object.keys(globalThis)
    .filter((name) => name !== "Convex")
    .sort(),
);

export const errorStatics = query(() => {
  const prepare = Object.getOwnPropertyDescriptor(Error, "prepareStackTrace");
  const limit = Object.getOwnPropertyDescriptor(Error, "stackTraceLimit");
  return [
    typeof Error.prepareStackTrace,
    [prepare?.enumerable, prepare?.configurable, prepare?.writable ?? "accessor"],
    Error.stackTraceLimit,
    [limit?.enumerable, limit?.configurable, limit?.writable ?? "accessor"],
    Object.getOwnPropertyNames(Error).sort(),
    typeof Error.captureStackTrace,
  ];
});

export const stackLines = query(() => {
  function inner(): string | undefined {
    return new Error("x").stack;
  }
  function outer(): string | undefined {
    return inner();
  }
  const anonymous = (() => new Error("y").stack)();
  class Built {
    stack: string | undefined;
    constructor() {
      this.stack = new Error("z").stack;
    }
  }
  return [
    shape(outer()).slice(0, 2),
    shape(anonymous).slice(0, 1),
    shape(new Built().stack).slice(0, 1),
    (new Error("lines").stack ?? "").endsWith("\n"),
    (new Error("lines").stack ?? "").startsWith("    at "),
  ];
});

export const stackLimit = query(() => {
  const limit = Error.stackTraceLimit;
  const depth = (n: number): string | undefined =>
    n === 0 ? new Error("deep").stack : depth(n - 1);
  try {
    const counts: unknown[] = [];
    for (const set of [0, 1, 3, 10]) {
      Error.stackTraceLimit = set;
      counts.push((depth(20) ?? "").split("\n").filter((line) => line.length > 0).length);
    }
    Error.stackTraceLimit = 0;
    counts.push(JSON.stringify(new Error("none").stack));
    return counts;
  } finally {
    Error.stackTraceLimit = limit;
  }
});

export const prepareOverridden = query(() => {
  const original = Error.prepareStackTrace;
  try {
    Error.prepareStackTrace = (error: Error, frames: unknown[]) => [
      error.message,
      Array.isArray(frames),
      typeof frames[0],
    ];
    const stack: unknown = new Error("custom").stack;
    Reflect.set(Error, "prepareStackTrace", undefined);
    const plain = new Error("plain").stack;
    return [stack, typeof plain];
  } finally {
    Error.prepareStackTrace = original;
  }
});

export const callSites = query(() => {
  const original = Error.prepareStackTrace;
  try {
    Error.prepareStackTrace = (_error: Error, frames: NodeJS.CallSite[]) =>
      frames
        .slice(0, 2)
        .map((frame) => [
          frame.getFunctionName(),
          typeof frame.getFileName(),
          typeof frame.getLineNumber(),
          typeof frame.getColumnNumber(),
          frame.isNative(),
          frame.isConstructor(),
          Object.prototype.toString.call(frame),
        ]);
    function named(): unknown {
      const holder: { stack?: unknown } = {};
      Error.captureStackTrace(holder);
      return holder.stack;
    }
    return named();
  } finally {
    Error.prepareStackTrace = original;
  }
});

export const captured = query(() => {
  function hidden(): { stack?: string } {
    const holder: { stack?: string } = {};
    Error.captureStackTrace(holder, hidden);
    return holder;
  }
  function visible(): { stack?: string } {
    return hidden();
  }
  const holder = visible();
  const descriptor = Object.getOwnPropertyDescriptor(holder, "stack");
  return [
    shape(holder.stack).slice(0, 1),
    [descriptor?.enumerable, descriptor?.writable, descriptor?.configurable],
  ];
});

export const throwingPrepare = query(() => {
  const original = Error.prepareStackTrace;
  try {
    Error.prepareStackTrace = () => {
      throw new RangeError("prepare threw");
    };
    return each([() => typeof new Error("e").stack]);
  } finally {
    Error.prepareStackTrace = original;
  }
});

export const regexpStatics = query(() => [
  Object.getOwnPropertyNames(RegExp).sort(),
  ["$1", "$&", "input", "lastMatch", "leftContext"].map((name) => typeof Reflect.get(RegExp, name)),
  typeof Reflect.get(Intl, "v8BreakIterator"),
]);
