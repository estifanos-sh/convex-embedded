// The language as application bundles use it, answered as Convex's V8 answers it.
import { query } from "./lib.ts";

class Counter {
  #n = 1;
  static base: number;
  static {
    Counter.base = 10;
  }
  bump(): number {
    this.#n += 1;
    return Counter.base + this.#n;
  }
  has(other: object): boolean {
    return #n in other;
  }
}

export const destructuredArgs = query(async () => {
  const f = async ({ x = 1 }: { x?: number }) => x + 1;
  return await f({});
});

export const blockScoping = query(() => {
  const fs: Array<() => number> = [];
  for (let i = 0; i < 3; i += 1) fs.push(() => i);
  return fs.map((f) => f());
});

export const asyncGenerators = query(async () => {
  async function* count() {
    for (let i = 1; i <= 3; i += 1) yield i;
  }
  let sum = 0;
  for await (const n of count()) sum += n;
  return sum;
});

export const spreadAndRest = query(() => {
  const { a, ...rest } = { a: 1, b: 2, c: 3 };
  return { ...rest, a };
});

export const optionalChaining = query(() => {
  const o: { p: { q?: number } } = { p: {} };
  let z: number | undefined;
  z ??= 5;
  return [o.p?.q ?? 7, o.p?.q?.toFixed(), z];
});

export const privateFields = query(() => {
  const c = new Counter();
  return [c.bump(), c.has(c), c.has({})];
});

export const es2022 = query(() => [
  [1, 2, 3].at(-1),
  Object.hasOwn({ k: 1 }, "k"),
  new Error("x", { cause: "y" }).cause,
]);

export const es2023 = query(() => {
  const xs = [3, 1, 2];
  return [xs.findLast((x) => x > 1), xs.toSorted(), xs.toReversed(), xs.with(0, 9), xs];
});

export const es2024 = query(async () => {
  const { promise, resolve } = Promise.withResolvers<number>();
  resolve(1);
  return [
    Object.groupBy([1, 2, 3], (x) => (x % 2 ? "odd" : "even")),
    [...Map.groupBy([1, 2], (x) => x > 1).keys()],
    "a\uD800".isWellFormed(),
    await promise,
    await Array.fromAsync([Promise.resolve(1), 2]),
    new ArrayBuffer(8).transfer(4).byteLength,
  ];
});

export const setMethods = query(() => [
  [...new Set([1, 2]).union(new Set([3]))],
  [...new Set([1, 2]).intersection(new Set([2, 3]))],
  new Set([1]).isSubsetOf(new Set([1, 2])),
]);

export const iteratorHelpers = query(() =>
  [1, 2, 3, 4]
    .values()
    .filter((x) => x % 2 === 0)
    .map((x) => x * 10)
    .toArray(),
);

export const bigint = query(() => String(10n ** 20n + 1n));

export const regexp = query(() => {
  const m = /(?<year>\d{4})-(?<month>\d{2})/.exec("2026-10");
  return [
    m?.groups?.year,
    "ab".replace(/(?<=a)b/, "c"),
    "aXbX".replaceAll("X", "-"),
    /\p{L}+/u.exec("héllo!")?.[0],
    /[\p{L}--[a-z]]/v.test("é"),
    [..."a1b2".matchAll(/\d/g)].map((x) => x[0]),
  ];
});

export const promiseCombinators = query(async () => {
  const settled = await Promise.allSettled([Promise.resolve(1), Promise.reject(new Error("no"))]);
  const any = await Promise.any([Promise.reject(new Error("a")), Promise.resolve(2)]);
  const race = await Promise.race([new Promise(() => {}), Promise.resolve(3)]);
  return [settled.map((s) => s.status), any, race];
});

export const iteration = query(() => [
  [1, [2, [3]]].flat(2),
  Object.fromEntries([["k", 1]]),
  Array.from(new Map([["a", 1]]).entries()),
]);

export const resolvingFunctions = query(async () => {
  let shape: unknown;
  await new Promise<void>((resolve, reject) => {
    shape = [resolve.length, resolve.name, Object.getOwnPropertyNames(reject), typeof resolve];
    resolve();
  });
  return shape;
});

export const generators = query(() => {
  function* g() {
    yield* [1, 2];
  }
  return [...g()];
});

export const proxyAndReflect = query(() => {
  const p = new Proxy<Record<string, string>>({}, { get: (_t, k) => `got ${String(k)}` });
  return [p.x, Reflect.ownKeys({ a: 1, [Symbol.iterator]: 2 }).length];
});

export const numberFormatting = query(() => [
  String(0.1 + 0.2),
  (1234.5678).toFixed(2),
  (255).toString(16),
  Number("1e21").toString(),
  (1e-7).toString(),
  parseFloat("3.14abc"),
  (123.456).toPrecision(4),
  (-0).toString(),
  (2 ** 53 + 2).toString(),
  (0.000001234).toExponential(2),
]);

export const json = query(() => [
  JSON.stringify({ b: 1, a: [1, "x", null], c: undefined }),
  JSON.parse('{"a":[1,{"b":2}]}').a[1].b,
  JSON.stringify(" \ud800"),
  JSON.stringify({ a: [1, { b: 2 }] }, null, 2),
  JSON.stringify(new Date(0)),
]);

export const sortStability = query(() =>
  [
    { k: 1, v: "a" },
    { k: 0, v: "b" },
    { k: 1, v: "c" },
    { k: 0, v: "d" },
  ]
    .sort((x, y) => x.k - y.k)
    .map((x) => x.v)
    .join(""),
);

export const dates = query(() => [
  new Date(Date.UTC(2026, 9, 17, 12)).toISOString(),
  Date.parse("2026-10-17T12:00:00Z"),
  Date.parse("2026-10-17"),
  Date.parse("2026-10-17T12:00:00"),
  new Date(0).getUTCFullYear(),
  new Date(0).toString(),
  new Date(0).toDateString(),
  new Date(0).toTimeString(),
  new Date(0).toUTCString(),
  new Date(2026, 0, 1).getTimezoneOffset(),
  new Date(2026, 0, 1, 12).getHours(),
  String(new Date(NaN)),
]);

export const normalize = query(() => ["é".normalize("NFC").length, "é".normalize("NFD").length]);

export const taggedTemplates = query(() => {
  const tag = (strings: TemplateStringsArray, ...values: unknown[]) =>
    strings.raw.join("|") + values.join(",");
  return tag`a${1}\n${2}c`;
});

export const functionSource = query(() => {
  const native = Math.max.toString();
  const bound = function bound() {}.bind(null).toString();
  return [native, bound, typeof Function.prototype.toString];
});

export const typedArrays = query(() => {
  const view = new DataView(new ArrayBuffer(8));
  view.setFloat64(0, Math.PI);
  return [
    Array.from(new Uint8Array(view.buffer)),
    new Float16Array([1.5, 65504])[1],
    Array.from(new Int8Array([127, 128, -129])),
    new BigInt64Array([2n ** 63n - 1n])[0]?.toString(),
  ];
});

export const globalNamesOfTheLanguage = query(() =>
  [
    "Iterator",
    "DisposableStack",
    "AsyncDisposableStack",
    "SuppressedError",
    "Float16Array",
    "SharedArrayBuffer",
    "Atomics",
    "WeakRef",
    "FinalizationRegistry",
    "escape",
    "unescape",
    "eval",
  ].map((name) => [name, typeof Reflect.get(globalThis, name)]),
);

export const indexSetterOnPrototypes = query(() => {
  const out: unknown[] = [];
  for (const proto of [Object.prototype, Array.prototype]) {
    let seen = "unset";
    Object.defineProperty(proto, "0", {
      set(value: unknown) {
        seen = String(value);
      },
      configurable: true,
    });
    let row: unknown[];
    try {
      const pushed: unknown[] = [];
      const length = pushed.push("a");
      const appended: unknown[] = [];
      appended[appended.length] = "b";
      row = [seen, length, pushed.length, appended.length, Object.hasOwn(pushed, "0")];
    } finally {
      Reflect.deleteProperty(proto, "0");
    }
    out.push(row);
  }
  return out;
});
