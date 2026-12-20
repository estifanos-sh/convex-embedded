// docs/spec/runtime/globals.yaml, Clone; docs/spec/runtime/engine.yaml, Gate
import { each, query } from "./lib.ts";

const kind = (value: unknown): string => Object.prototype.toString.call(value);

export const shape = query(() => {
  const found = Object.getOwnPropertyDescriptor(globalThis, "structuredClone");
  return [
    [found?.enumerable, found?.writable, found?.configurable],
    structuredClone.name,
    structuredClone.length,
    "prototype" in structuredClone,
  ];
});

export const primitives = query(() => {
  const values: unknown[] = [
    "hello",
    "",
    0,
    1.5,
    Number.NaN,
    Infinity,
    true,
    false,
    null,
    undefined,
    10n,
  ];
  return [
    values.map((value) => Object.is(structuredClone(value), value)),
    Object.is(structuredClone(-0), -0),
    structuredClone(undefined) === undefined,
    Reflect.apply(structuredClone, undefined, []) === undefined,
  ];
});

export const objects = query(() => {
  const source = { a: ["b", "c"], d: 1, nested: { e: { f: [null, true] } }, 2: "two", 1: "one" };
  const cloned = structuredClone(source);
  class Point {
    constructor(
      readonly x: number,
      readonly y: number,
    ) {}
    get sum(): number {
      return this.x + this.y;
    }
  }
  const point = structuredClone(new Point(1, 2));
  const symbolKeyed = structuredClone({ [Symbol("k")]: 1, visible: 2 });
  const hidden = Object.defineProperty({ shown: 1 }, "hidden", { value: 2, enumerable: false });
  const getter = structuredClone({
    get computed() {
      return 42;
    },
  });
  const nullProto = structuredClone(Object.assign(Object.create(null), { a: 1 }));
  return [
    cloned,
    cloned !== source,
    cloned.a !== source.a,
    Object.keys(cloned),
    point,
    Object.getPrototypeOf(point) === Object.prototype,
    "sum" in point,
    Object.getOwnPropertySymbols(symbolKeyed).length,
    symbolKeyed,
    structuredClone(hidden),
    getter,
    Object.getOwnPropertyDescriptor(getter, "computed")?.writable,
    Object.getPrototypeOf(nullProto) === Object.prototype,
    nullProto,
  ];
});

export const arrays = query(() => {
  // eslint-disable-next-line no-sparse-arrays -- docs/spec/runtime/engine.yaml, Gate
  const holey = [1, , 3];
  const extra = Object.assign([1, 2], { named: "x" });
  const sparse: unknown[] = [];
  sparse[5] = "five";
  const clonedHoley = structuredClone(holey);
  const clonedExtra = structuredClone(extra);
  const clonedSparse = structuredClone(sparse);
  return [
    clonedHoley.length,
    1 in clonedHoley,
    clonedExtra.length,
    Object.keys(clonedExtra),
    Reflect.get(clonedExtra, "named"),
    clonedSparse.length,
    Object.keys(clonedSparse),
    Array.isArray(structuredClone([])),
    structuredClone([[1, [2]], { a: [3] }]),
  ];
});

export const builtins = query(() => {
  const date = structuredClone(new Date(100_000));
  const invalid = structuredClone(new Date(Number.NaN));
  const regex = /a+b/gimsuy;
  regex.lastIndex = 3;
  const clonedRegex = structuredClone(regex);
  const map = structuredClone(
    new Map<unknown, unknown>([
      [1, { two: 2 }],
      [{ k: 1 }, "object key"],
      ["s", [3]],
    ]),
  );
  const set = structuredClone(new Set<unknown>([1, "a", { b: 2 }]));
  return [
    date instanceof Date,
    date.getTime(),
    Number.isNaN(invalid.getTime()),
    clonedRegex instanceof RegExp,
    clonedRegex.source,
    clonedRegex.flags,
    clonedRegex.lastIndex,
    String(structuredClone(/x/dv)),
    map instanceof Map,
    [...map.entries()],
    set instanceof Set,
    [...set],
    kind(structuredClone(Object(1))),
    structuredClone(Object(1)).valueOf(),
    kind(structuredClone(Object("s"))),
    kind(structuredClone(Object(false))),
    kind(structuredClone(Object(5n))),
    typeof structuredClone(Object(5n)),
    structuredClone(Object.assign(Object("s"), { extra: 1 })).extra,
  ];
});

export const subclasses = query(() => {
  class Dated extends Date {}
  class Mapped extends Map<number, number> {}
  class Listed extends Array<number> {}
  class Bytes extends Uint8Array {}
  return [
    kind(structuredClone(new Dated(5))),
    structuredClone(new Dated(5)) instanceof Dated,
    structuredClone(new Mapped([[1, 2]])) instanceof Mapped,
    [...structuredClone(new Mapped([[1, 2]]))],
    structuredClone(Listed.from([1, 2])) instanceof Listed,
    structuredClone(Listed.from([1, 2])),
    structuredClone(new Bytes([1, 2])) instanceof Bytes,
    kind(structuredClone(new Bytes([1, 2]))),
  ];
});

export const buffers = query(() => {
  const buffer = new ArrayBuffer(8);
  new Uint8Array(buffer).set([0, 1, 2, 3, 4, 5, 6, 7]);
  const clonedBuffer = structuredClone(buffer);
  const view = new Uint16Array(buffer, 2, 2);
  const clonedView = structuredClone(view);
  const pair = structuredClone({
    a: new Uint8Array(buffer, 1, 2),
    b: new Uint8Array(buffer, 4, 2),
    buffer,
  });
  const dataView = structuredClone(new DataView(buffer, 3, 4));
  const resizable = structuredClone(new ArrayBuffer(2, { maxByteLength: 16 }));
  const kinds = [
    Int8Array,
    Uint8Array,
    Uint8ClampedArray,
    Int16Array,
    Uint16Array,
    Int32Array,
    Uint32Array,
    Float32Array,
    Float64Array,
    BigInt64Array,
    BigUint64Array,
  ];
  return [
    clonedBuffer instanceof ArrayBuffer,
    clonedBuffer !== buffer,
    Array.from(new Uint8Array(clonedBuffer)),
    kind(clonedView),
    [clonedView.byteOffset, clonedView.length, clonedView.buffer.byteLength],
    Array.from(clonedView),
    pair.a.buffer === pair.b.buffer,
    pair.a.buffer === pair.buffer,
    [pair.a.byteOffset, pair.b.byteOffset],
    kind(dataView),
    [dataView.byteOffset, dataView.byteLength, dataView.getUint8(0)],
    [resizable.byteLength, resizable.resizable, resizable.maxByteLength],
    kinds.map((type) => kind(structuredClone(new type(2)))),
    Array.from(structuredClone(new Float64Array([1.5, Number.NaN, -0])), (x) =>
      Object.is(x, -0) ? "-0" : x,
    ),
    structuredClone(new ArrayBuffer(0)).byteLength,
  ];
});

export const errors = query(() => {
  const plain = new Error("test");
  const cloned = structuredClone(plain);
  const typed = structuredClone(new TypeError("typed", { cause: { why: 1 } }));
  const kinds = [
    EvalError,
    RangeError,
    ReferenceError,
    SyntaxError,
    TypeError,
    URIError,
    AggregateError,
  ].map((type) => {
    const made =
      type === AggregateError ? new AggregateError([1], "agg") : Reflect.construct(type, ["m"]);
    const copy = structuredClone(made);
    return [copy.name, copy.constructor.name, copy.message, "errors" in copy];
  });
  class Refused extends Error {
    code = 7;
    constructor(message: string) {
      super(message);
      this.name = "Refused";
    }
  }
  const refused = structuredClone(new Refused("no"));
  const renamed = Object.assign(new Error("r"), { name: "RangeError" });
  const noMessage = structuredClone(new Error());
  const objectMessage = Object.assign(new Error(), { message: { toString: () => "coerced" } });
  return [
    cloned instanceof Error,
    cloned.message,
    cloned !== plain,
    typeof cloned.stack,
    cloned.stack === plain.stack,
    Object.getOwnPropertyNames(cloned).sort(),
    Object.keys(cloned),
    typed.name,
    typed.cause,
    Object.getOwnPropertyDescriptor(typed, "cause")?.enumerable,
    kinds,
    [refused.name, refused.message, "code" in refused, refused instanceof Error],
    [structuredClone(renamed).name, structuredClone(renamed) instanceof RangeError],
    ["message" in noMessage, Object.getOwnPropertyNames(noMessage).sort()],
    structuredClone(objectMessage).message,
    String(structuredClone(new DOMException("dom", "DataError"))),
  ];
});

export const identity = query(() => {
  const shared = { s: 1 };
  const graph: Record<string, unknown> = { a: shared, b: shared, list: [shared] };
  graph.self = graph;
  const cloned = structuredClone(graph);
  const recursiveArray: unknown[] = [1];
  recursiveArray.push(recursiveArray);
  const clonedArray = structuredClone(recursiveArray);
  const map = new Map<unknown, unknown>();
  map.set(map, map);
  const clonedMap = structuredClone(map);
  return [
    cloned.a === cloned.b,
    Array.isArray(cloned.list) && cloned.list[0] === cloned.a,
    cloned.self === cloned,
    cloned.a !== shared,
    clonedArray[1] === clonedArray,
    clonedMap.get(clonedMap) === clonedMap,
  ];
});

export const refusals = query(() =>
  each([
    () => structuredClone(() => 1),
    () => structuredClone(function named() {}),
    () => structuredClone(Symbol("test")),
    () => structuredClone(Symbol()),
    () => structuredClone({ nested: { fn: () => 2 } }),
    () => structuredClone(new WeakMap()),
    () => structuredClone(new WeakSet()),
    () => structuredClone(Promise.resolve(1)),
    () => structuredClone(new Proxy({}, {})),
    () => structuredClone(new Proxy([], {})),
    () => structuredClone(Math.max),
    () => structuredClone(class Named {}),
    () => structuredClone((function* gen() {})()),
    () => structuredClone([1, 2].values()),
    () => structuredClone(new Map([[1, 2]]).entries()),
    () => structuredClone(Object(Symbol("boxed"))),
    () => structuredClone(new SharedArrayBuffer(4)),
    () => structuredClone(Math.max.bind(null)),
  ]),
);

export const throwingGetter = query(() =>
  each([
    () =>
      structuredClone({
        get boom() {
          throw new RangeError("getter threw");
        },
      }),
    () => {
      const order: string[] = [];
      structuredClone({
        get a() {
          order.push("a");
          return 1;
        },
        get b() {
          order.push("b");
          return 2;
        },
      });
      return order;
    },
    () => {
      const target: Record<string, unknown> = { a: 1, b: 2 };
      Object.defineProperty(target, "a", {
        enumerable: true,
        get() {
          delete target.b;
          return 1;
        },
      });
      return structuredClone(target);
    },
  ]),
);

export const detached = query(() => {
  const buffer = new ArrayBuffer(4);
  const view = new Uint8Array(buffer);
  buffer.transfer();
  return each([() => structuredClone(buffer), () => structuredClone(view)]);
});

export const withTransfer = query(() => {
  const buffer = new ArrayBuffer(8);
  return each([() => structuredClone(buffer, { transfer: [buffer] })]);
});

export const withOptions = query(() =>
  each([
    () => structuredClone(1, {}),
    () => structuredClone({ a: 1 }, { transfer: [] }),
    () => Reflect.apply(structuredClone, undefined, [1, null]),
    () => Reflect.apply(structuredClone, undefined, [1, { transfer: new Set() }]),
    () => Reflect.apply(structuredClone, undefined, [1, 5]),
    () => Reflect.apply(structuredClone, undefined, [1, { transfer: 5 }]),
    () => Reflect.apply(structuredClone, undefined, [1, { transfer: [1] }]),
    () => {
      try {
        structuredClone(1, { transfer: [new ArrayBuffer(1)] });
        return "cloned";
      } catch (error) {
        return [error instanceof DOMException, (error as DOMException).name];
      }
    },
  ]),
);
