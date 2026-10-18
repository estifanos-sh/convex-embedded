// Errors as Convex's V8 shapes them: names, messages, stacks, and the TypeError texts V8 prints
// for a property of null or undefined and a call of a non-function (its CallPrinter's rendering
// of the callee). Each callee is a parameter's, so no bundler folds it into another shape.
import { each, query } from "./lib.ts";

type Loose = Record<string, any>;

const read = (o: Loose | null | undefined, key: string | number | symbol) =>
  (o as Loose)[key as string];
const write = (o: Loose | null | undefined, key: string) => {
  (o as Loose)[key] = 1;
};

export const nameMessageToString = query(() => {
  const e = new TypeError("bad", { cause: 1 });
  return [e.name, e.message, String(e), e.cause, e instanceof Error];
});

export const propertyOfNull = query(() =>
  each([
    () => read(null, "x"),
    () => read(undefined, "x"),
    () => read(null, 0),
    () => read(undefined, Symbol("s")),
    () => write(null, "x"),
    () => write(undefined, "y"),
    (o?: { a?: { b: number } }) => o!.a!.b,
  ]),
);

export const callOfNonFunction = query(() =>
  each([
    (o: Loose = {}) => o.f(),
    (o: Loose = { a: { b: {} } }) => o.a.b.c(),
    (o: Loose = { 0: 1 }) => o[0](),
    (o: Loose = {}, k = "key") => o[k](),
    // @ts-expect-error -- the row calls what is not a function, for V8's text
    (f: Loose = () => 1) => f()(),
    (o: Loose = { a: () => ({}) }) => o.a().c(),
    (o: Loose = {}) => o["f"](),
    (o?: Loose) => o?.f(),
    (o: Loose = {}) => o?.f(),
    (x: any = 1) => x(),
    (s: any = "s") => s.nope(),
    (o: Loose = {}, xs: number[] = [1]) => o.f(...xs),
    (o: Loose = {}) => o.f`t`,
    (C: any = 1) => new C(),
    (o: Loose = { C: {} }) => new o.C(),
    function (this: unknown) {
      return (this as Loose).f();
    }.bind({}),
  ]),
);

export const referenceErrors = query(() =>
  each([
    () => Reflect.get(globalThis, "nowhere").x,
    () => {
      // @ts-expect-error a free name no scope declares, which the row probes
      return undeclaredName;
    },
    () => {
      const run = () => late;
      const value = run();
      const late = 1;
      return value;
    },
  ]),
);

export const stackOverflow = query(() =>
  each([
    () => {
      const deep = (n: number): number => deep(n + 1) + 1;
      return deep(0);
    },
  ]),
);

export const jsonParse = query(() => each([() => JSON.parse("{"), () => JSON.parse('{"a":}')]));

export const captureStackTrace = query(() => {
  const o: { stack?: string } = {};
  Error.captureStackTrace(o);
  return typeof o.stack;
});

export const aggregateError = query(async () => {
  try {
    await Promise.any([Promise.reject(new Error("a"))]);
    return "resolved";
  } catch (e) {
    return e instanceof AggregateError ? [e.name, e.errors.length, e.message] : String(e);
  }
});

/** Convex's stacks name each frame's function and its location, with no header line. */
export const stackShape = query(() => {
  function named() {
    return new Error("x").stack ?? "";
  }
  const lines = named().split("\n");
  return [
    lines.length > 1,
    lines.every((line) => /^ {4}at .+$/.test(line)),
    /^ {4}at named \(.+:\d+:\d+\)$/.test(lines[0] ?? ""),
    Error.stackTraceLimit,
    typeof Error.prepareStackTrace,
  ];
});

export const customErrorSubclass = query(() => {
  class Refused extends Error {
    constructor(message: string) {
      super(message);
      this.name = "Refused";
    }
  }
  const e = new Refused("no");
  return [String(e), e instanceof Refused, e instanceof Error, /^ {4}at /.test(e.stack ?? "")];
});

export const thrownUncaught = query(() => {
  function deep(): never {
    throw new TypeError("boom");
  }
  return deep();
});

export const thrownString = query(() => {
  throw "a string";
});

export const thrownObject = query(() => {
  throw { code: 7 };
});
