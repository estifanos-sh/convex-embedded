// docs/spec/runtime/engine.yaml, Gate
import { actionGeneric, makeFunctionReference, mutationGeneric, queryGeneric } from "convex/server";
import { v } from "convex/values";

import { answer, each, query } from "./lib.ts";

export const setTimeoutInQuery = queryGeneric({
  args: {},
  handler: async () => {
    const id = setTimeout(() => {}, 0);
    return answer(typeof id);
  },
});

export const setTimeoutInMutation = mutationGeneric({
  args: {},
  handler: async () => {
    setTimeout(() => {}, 10);
    return answer("scheduled");
  },
});

export const fetchInQuery = query(() => each([() => fetch("https://example.com")]));

export const codeFromStrings = query(() =>
  each([
    () => eval("1 + 1"),
    () => (0, eval)("1 + 1"),
    () => new Function("return 1")(),
    // eslint-disable-next-line @typescript-eslint/no-implied-eval -- docs/spec/runtime/globals.yaml, Eval
    () => Function("return 1")(),
    () => new (Object.getPrototypeOf(async () => {}).constructor)("return 1"),
    () => new (Object.getPrototypeOf(function* () {}).constructor)("yield 1"),
    () => typeof eval,
  ]),
);

export const cryptographicRandomnessInQuery = query(() =>
  each([() => crypto.subtle.generateKey({ name: "HMAC", hash: "SHA-256" }, true, ["sign"])]),
);

export const unhandledRejection = queryGeneric({
  args: {},
  handler: async () => {
    void Promise.reject(new Error("unhandled"));
    return answer("done");
  },
});

export const rejectionHandledLater = queryGeneric({
  args: {},
  handler: async () => {
    const p = Promise.reject(new Error("later"));
    await null;
    p.catch(() => {});
    return answer("done");
  },
});

export const neverResolves = queryGeneric({
  args: {},
  handler: async () => {
    await new Promise(() => {});
    return answer("done");
  },
});

export const endlessLoop = mutationGeneric({
  args: {},
  handler: async () => {
    for (;;) {
      // docs/spec/runtime/limits/transactions.yaml, Execution
    }
  },
});

export const endlessLoopCaught = queryGeneric({
  args: {},
  handler: async () => {
    try {
      for (;;) {
        // docs/spec/runtime/engine.yaml, Ended
      }
    } catch {
      return answer("caught");
    }
  },
});

export const returnsUndefined = queryGeneric({ args: {}, handler: async () => undefined });

export const returnsInvalidValue = queryGeneric({
  args: {},
  handler: async () => ({ fn: answer, nested: [undefined] }),
});

// docs/spec/runtime/engine.yaml, Encoded
export const returnsHoles = queryGeneric({
  args: {},
  handler: async () => {
    const mixed: number[] = [];
    mixed[1] = 7;
    const empty: number[] = [];
    empty.length = 2;
    const inherited: number[] = [];
    inherited.length = 2;
    Object.setPrototypeOf(inherited, Object.create(Array.prototype, { 0: { value: 5 } }));
    return { mixed, empty, inherited, nested: [{ mixed }] };
  },
});

export const returnsDeletedElement = mutationGeneric({
  args: {},
  handler: async () => {
    const list = [0, 7];
    return {
      get first() {
        Object.defineProperty(list, 0, {
          configurable: true,
          enumerable: true,
          get: () => {
            Reflect.deleteProperty(list, 0);
            return undefined;
          },
        });
        return 1;
      },
      list,
    };
  },
});

export const returnsUnreadHole = mutationGeneric({
  args: {},
  handler: async () => {
    const list: number[] = [];
    list[1] = 7;
    const unread = new Proxy(Array.prototype, {
      has: (target, key) => key !== "0" && Reflect.has(target, key),
      get: (target, key) => {
        if (key === "0") throw new Error("a hole was read");
        return Reflect.get(target, key);
      },
    });
    return { list: Object.setPrototypeOf(list, unread) };
  },
});

const ended = async (call: () => Promise<unknown>): Promise<string> => {
  try {
    await call();
    return "returned";
  } catch (error) {
    return error instanceof Error ? error.message.trim() : "";
  }
};

// docs/spec/runtime/kernel.yaml, Bounded
export const returnsLongArray = queryGeneric({
  args: {},
  handler: async () => Array.from({ length: 8193 }, () => null),
});

export const returnsLongMutation = mutationGeneric({
  args: {},
  handler: async (ctx) => {
    await ctx.db.insert("items", { n: 8193, tag: "long" });
    return { deep: [Array.from({ length: 8193 }, () => null)] };
  },
});

export const returnsLongFull = queryGeneric({
  args: {},
  handler: async () => ({ full: Array.from({ length: 8192 }, () => null) }),
});

export const returnsLongWide = queryGeneric({
  args: {},
  handler: async () => [Object.fromEntries(Array.from({ length: 1025 }, (_, i) => [`f${i}`, i]))],
});

export const returnsLongWideFull = queryGeneric({
  args: {},
  handler: async () => Object.fromEntries(Array.from({ length: 1024 }, (_, i) => [`f${i}`, i])),
});

export const returnsLongInner = queryGeneric({
  args: {},
  handler: async () =>
    Array.from({ length: 8200 }, (_, at) =>
      at === 8199 ? Array.from({ length: 8193 }, () => at) : at,
    ),
});

export const returnsLongDeep = queryGeneric({
  args: {},
  handler: async () => Array.from({ length: 65 }).reduce<unknown>((inner) => [inner], null),
});

export const returnsLongDeepFull = queryGeneric({
  args: {},
  handler: async () => Array.from({ length: 64 }).reduce<unknown>((inner) => [inner], null),
});

export const returnsLongDeclared = queryGeneric({
  args: {},
  returns: v.string(),
  handler: async () => Array.from({ length: 8193 }, () => null) as never,
});

export const returnsLongLarge = queryGeneric({
  args: {},
  handler: async () => Array.from({ length: 8193 }, () => "x".repeat(2100)),
});

export const returnsLargeDeclared = queryGeneric({
  args: {},
  returns: v.number(),
  handler: async () => "x".repeat(17 * 1024 * 1024) as never,
});

export const returnsLongNested = queryGeneric({
  args: {},
  handler: async (ctx) => {
    const caught: string[] = [];
    for (const name of ["Array", "Wide", "Declared"])
      caught.push(
        await ended(() =>
          ctx.runQuery(makeFunctionReference<"query">(`runtime:returnsLong${name}`)),
        ),
      );
    return caught;
  },
});

const FULL = 16 * 1024 * 1024 - 2;

export const returnsLargeFull = queryGeneric({
  args: {},
  handler: async () => "x".repeat(FULL),
});

export const returnsLargeNestedFull = queryGeneric({
  args: {},
  handler: async () => ({
    rows: Array.from({ length: 8000 }, (_, at) => ({ at, body: { text: "x".repeat(2040) } })),
  }),
});

export const returnsLargePast = queryGeneric({
  args: {},
  handler: async () => "x".repeat(FULL + 1),
});

export const returnsLargeMutation = mutationGeneric({
  handler: async (ctx, { size, tag }: { size?: number; tag?: string }) => {
    await ctx.db.insert("items", { n: 16, tag: tag ?? "whole" });
    return "x".repeat(size ?? 0);
  },
});

export const returnsLargeRollback = mutationGeneric({
  args: {},
  handler: async (ctx) => {
    const caught: unknown[] = [];
    for (const size of [FULL, FULL + 1]) {
      const tag = `large ${size}`;
      caught.push(
        await ended(() =>
          ctx.runMutation(makeFunctionReference<"mutation">("runtime:returnsLargeMutation"), {
            size,
            tag,
          }),
        ),
      );
      const kept = await ctx.db
        .query("items")
        .withIndex("by_tag_n", (q) => q.eq("tag", tag))
        .collect();
      caught.push(kept.length);
    }
    return caught;
  },
});

export const returnsLargeNested = queryGeneric({
  args: {},
  handler: async (ctx) =>
    await ended(() => ctx.runQuery(makeFunctionReference<"query">("runtime:returnsLargeDeclared"))),
});

export const returnsLargeTaken = queryGeneric({ handler: async () => null });

export const returnsLargeWritten = mutationGeneric({ handler: async () => null });

const oversent = (call: (args: { text: string }) => Promise<unknown>) =>
  ended(() => call({ text: "x".repeat(FULL + 1) }));

export const returnsLargeArguments = mutationGeneric({
  args: {},
  handler: async (ctx) =>
    await oversent((args) =>
      ctx.runMutation(makeFunctionReference<"mutation">("runtime:returnsLargeWritten"), args),
    ),
});

export const returnsLargeQueried = queryGeneric({
  args: {},
  handler: async (ctx) =>
    await oversent((args) =>
      ctx.runQuery(makeFunctionReference<"query">("runtime:returnsLargeTaken"), args),
    ),
});

export const returnsLargeNumbered = queryGeneric({
  args: { text: v.optional(v.number()) },
  handler: async () => null,
});

export const returnsLargeNumberedWritten = mutationGeneric({
  args: { text: v.optional(v.number()) },
  handler: async () => null,
});

export const returnsLargeTyped = queryGeneric({
  args: {},
  handler: async (ctx) =>
    await oversent((args) =>
      ctx.runQuery(makeFunctionReference<"query">("runtime:returnsLargeNumbered"), args),
    ),
});

export const returnsLargeTypedQueried = mutationGeneric({
  args: {},
  handler: async (ctx) =>
    await oversent((args) =>
      ctx.runQuery(makeFunctionReference<"query">("runtime:returnsLargeNumbered"), args),
    ),
});

export const returnsLargeTypedMutation = mutationGeneric({
  args: {},
  handler: async (ctx) =>
    await oversent((args) =>
      ctx.runMutation(
        makeFunctionReference<"mutation">("runtime:returnsLargeNumberedWritten"),
        args,
      ),
    ),
});

export const returnsLongRollback = mutationGeneric({
  args: {},
  handler: async (ctx) => {
    const caught = await ended(() =>
      ctx.runMutation(makeFunctionReference<"mutation">("runtime:returnsLongMutation")),
    );
    const kept = await ctx.db
      .query("items")
      .withIndex("by_tag_n", (q) => q.eq("tag", "long"))
      .collect();
    return { caught, kept: kept.length };
  },
});

export const returnsProxyArray = mutationGeneric({
  args: {},
  handler: async () => ({ list: new Proxy([1, 7], {}) }),
});

export const returnsProxyTrapped = mutationGeneric({
  args: {},
  handler: async () => {
    const read: string[] = [];
    const list = new Proxy(new Proxy([1, 7, 9], {}), {
      has: (target, key) => {
        read.push(`has ${String(key)}`);
        return key !== "1" && Reflect.has(target, key);
      },
      get: (target, key) => {
        read.push(String(key));
        return key === "0" ? "trapped" : Reflect.get(target, key);
      },
    });
    return [list, new Proxy({ b: 2, a: new Proxy([], {}) }, {}), read];
  },
});

const thrownAt = (at: string) =>
  mutationGeneric({
    args: {},
    handler: async () => ({
      list: new Proxy([1], {
        get: (target, key) => {
          if (key === at) throw new TypeError(`${at} read`);
          return Reflect.get(target, key);
        },
      }),
    }),
  });

export const returnsProxyMapThrown = thrownAt("map");

export const returnsProxyConstructorThrown = thrownAt("constructor");

export const returnsProxyMapped = mutationGeneric({
  args: {},
  handler: async () => {
    const mapped = (map: unknown) =>
      new Proxy([1, 2], {
        get: (target, key) => (key === "map" ? map : Reflect.get(target, key)),
      });
    class Doubled extends Array<unknown> {}
    const itself: unknown[] = mapped(() => itself);
    return [
      mapped(() => ["another", { of: [3, null] }]),
      mapped((each: (item: unknown, at: number) => unknown) => [each({ n: 5 }, 0), each([], 1)]),
      mapped((each: (item: unknown, at: number) => Record<string, unknown>) => [
        typeof each(1n, 0),
        typeof each(new ArrayBuffer(1), 1).$bytes,
      ]),
      mapped((each: (item: unknown, at: number) => object) => [
        0 in each(Array(1), 0),
        each.length,
        each(Array(1), 1),
      ]),
      mapped(() => "no list"),
      mapped(() => undefined),
      { kept: 1, left: mapped(() => undefined) },
      itself,
      new Proxy([4, [5]], {
        get: (target, key) => (key === "constructor" ? Doubled : Reflect.get(target, key)),
      }),
    ];
  },
});

export const returnsProxyMappedNothing = mutationGeneric({
  args: {},
  handler: async () =>
    new Proxy([1], {
      get: (target, key) => (key === "map" ? () => undefined : Reflect.get(target, key)),
    }),
});

export const returnsProxySpelled = mutationGeneric({
  handler: async (_ctx, { nested }: { nested?: boolean }) => {
    if (nested !== true) return null;
    const mapped = (map: unknown) =>
      new Proxy([-0, 7n, Infinity, new ArrayBuffer(3)], {
        get: (target, key) => (key === "map" ? map : Reflect.get(target, key)),
      });
    return [
      mapped(Array.prototype.map),
      mapped(() => ({ $integer: "BQAAAAAAAAA=" })),
      mapped(() => [{ $float: "AAAAAAAA8H8=" }, { of: { $bytes: "AAA=" } }]),
    ];
  },
});

export const returnsProxyDecoded = mutationGeneric({
  args: {},
  handler: async (ctx) => {
    const shown = (value: unknown): unknown =>
      value instanceof ArrayBuffer
        ? `${value.byteLength} bytes`
        : Array.isArray(value)
          ? value.map(shown)
          : typeof value === "object" && value !== null
            ? Object.entries(value).map(([key, held]) => [key, shown(held)])
            : `${typeof value} ${Object.is(value, -0) ? "-0" : String(value)}`;
    return shown(
      await ctx.runMutation(makeFunctionReference<"mutation">("runtime:returnsProxySpelled"), {
        nested: true,
      }),
    );
  },
});

const contexted = (): unknown[] =>
  new Proxy([1, 2], {
    get: (target, key) =>
      key !== "map"
        ? Reflect.get(target, key)
        : (each: (item: unknown, at: unknown) => unknown) => {
            let spelled = 0;
            const at = {
              toString: () => {
                spelled += 1;
                return "at";
              },
            };
            const caught = (item: unknown, index: unknown): string => {
              try {
                return JSON.stringify(each(item, index));
              } catch (error) {
                return error instanceof Error ? `${error.name}: ${error.message}` : "no Error";
              }
            };
            each(1, at);
            return [spelled, caught(undefined, 0), caught({ of: [new Set()] }, at)];
          },
  });

export const returnsProxyContext = mutationGeneric({
  args: {},
  handler: async () => contexted(),
});

export const returnsProxyContextNested = mutationGeneric({
  args: {},
  handler: async () => ({
    a: 1,
    kept: [0, contexted(), [new Proxy([contexted()], {})]],
    "0": contexted(),
  }),
});

export const returnsProxyItemInvalidNested = mutationGeneric({
  args: {},
  handler: async () => ({ kept: [0, { list: new Proxy([1, [new Map([[1, 2]])]], {}) }] }),
});

const answering = (map: () => unknown): unknown[] =>
  new Proxy([0], {
    get: (target, key) => (key === "map" ? map : Reflect.get(target, key)),
  });

export const returnsProxySiblings = mutationGeneric({
  args: {},
  handler: async () => {
    const shared = [1];
    return [
      answering(() => shared),
      answering(() => {
        shared[0] = 2;
        return 3;
      }),
      answering(() => ({ toJSON: (key: string) => key })),
    ];
  },
});

export const returnsProxySiblingsKeyed = mutationGeneric({
  args: {},
  handler: async () => {
    const read: string[] = [];
    const keyed = () =>
      answering(() => ({
        toJSON: (key: string) => {
          read.push(`toJSON ${key}`);
          return [key, ...read];
        },
      }));
    return {
      b: keyed(),
      a: { of: [0, keyed(), answering(() => undefined)], left: answering(() => undefined) },
      "10": keyed(),
      "9": keyed(),
      get c() {
        read.push("get c");
        return keyed();
      },
    };
  },
});

export const returnsProxySiblingInvalid = mutationGeneric({
  args: {},
  handler: async () => [
    answering(() => ({
      toJSON: () => {
        throw new TypeError("its answer was spelled");
      },
    })),
    new Set([1]),
  ],
});

export const returnsProxySpelledThrown = mutationGeneric({
  args: {},
  handler: async () => [
    answering(() => ({
      toJSON: () => {
        throw new TypeError("its answer was spelled");
      },
    })),
    1,
  ],
});

export const returnsProxySiblingField = mutationGeneric({
  args: {},
  handler: async () => {
    const inner = { z: 1, y: [1] };
    const whole: Record<string, unknown> = {
      c: inner,
      a: answering(() => {
        whole.b = 2;
        whole.d = "added";
        delete whole.c;
        inner.z = 2;
        inner.y.push(2);
        return [1];
      }),
      b: 1,
    };
    return whole;
  },
});

export const returnsFieldsRead = mutationGeneric({
  args: {},
  handler: async () => {
    const read: string[] = [];
    const logged = (name: string, held: unknown) => ({
      enumerable: true,
      configurable: true,
      get: () => {
        read.push(name);
        return held;
      },
    });
    const inner = Object.defineProperties({}, { n: logged("inner n", 1), m: logged("inner m", 2) });
    const whole: object = Object.defineProperties(
      {},
      {
        z: logged("z", inner),
        read: { enumerable: true, value: read },
        "2": logged("2", null),
        b: {
          enumerable: true,
          get: () => {
            read.push("b");
            Reflect.deleteProperty(whole, "a");
            Reflect.deleteProperty(whole, "constructor");
            Object.defineProperty(whole, "hidden", { enumerable: false });
            Object.defineProperty(whole, "shown", { enumerable: true });
            Object.defineProperty(whole, "added", { enumerable: true, value: 1 });
            return 1;
          },
        },
        a: logged("a", 1),
        constructor: logged("constructor", 2),
        hidden: logged("hidden", 3),
        shown: { ...logged("shown", 4), enumerable: false },
        never: { ...logged("never", 5), enumerable: false },
        "1": logged("1", undefined),
      },
    );
    const plain = {
      get z() {
        Reflect.deleteProperty(this, "constructor");
        return 1;
      },
      constructor: 2,
    };
    return [whole, plain];
  },
});

export const returnsProxyObjectTrapped = mutationGeneric({
  args: {},
  handler: async () => {
    const read: string[] = [];
    const held = new Proxy(
      { b: 1, a: { n: 1 }, hidden: 2 },
      {
        ownKeys: (target) => {
          read.push("ownKeys");
          return Reflect.ownKeys(target);
        },
        getOwnPropertyDescriptor: (target, key) => {
          read.push(`own ${String(key)}`);
          const own = Reflect.getOwnPropertyDescriptor(target, key);
          return key === "hidden" && own !== undefined ? { ...own, enumerable: false } : own;
        },
        get: (target, key) => {
          read.push(`get ${String(key)}`);
          return Reflect.get(target, key);
        },
      },
    );
    return [Object.create(null), new Proxy({ kept: 1 }, {}), held, read];
  },
});

export const returnsProxyNamed = mutationGeneric({
  args: {},
  handler: async () => ({
    toJSON: new Proxy([1], {}),
    map: [new Proxy([2], {})],
    constructor: new Proxy([3], {}),
  }),
});

export const returnsArrayMapped = mutationGeneric({
  args: {},
  handler: async () => {
    class Listed extends Array<unknown> {
      override map(): never[] {
        return Object.assign([], ["its own"]);
      }
    }
    return [Object.assign([1, 2], { map: () => ["another"] }), Listed.of(1, 2)];
  },
});

export const returnsProxyArgumentTaken = mutationGeneric({
  handler: async (_ctx, args: { list?: unknown }) => args.list ?? null,
});

export const returnsProxyArgument = mutationGeneric({
  args: {},
  handler: async (ctx) =>
    await ctx.runMutation(makeFunctionReference<"mutation">("runtime:returnsProxyArgumentTaken"), {
      list: answering(() => ["another"]),
    }),
});

export const returnsArrayAccessed = mutationGeneric({
  args: {},
  handler: async () => {
    let reads = 0;
    return Object.defineProperty([0], "map", {
      get: () => {
        reads += 1;
        const read = reads;
        return () => [read];
      },
    });
  },
});

export const returnsProxyArgumentsTaken = mutationGeneric({
  handler: async (_ctx, args: Record<string, unknown>) => args,
});

export const returnsProxyArguments = mutationGeneric({
  args: {},
  handler: async (ctx) => {
    const shared = [1];
    return await ctx.runMutation(
      makeFunctionReference<"mutation">("runtime:returnsProxyArgumentsTaken"),
      {
        a: answering(() => ({ toJSON: (key: string) => key })),
        b: answering(() => ({ x: undefined, y: 1 })),
        c: answering(() => shared),
        d: answering(() => {
          shared.push(2);
          return 0;
        }),
      },
    );
  },
});

export const returnsProxyArgumentCaught = mutationGeneric({
  args: {},
  handler: async (ctx) =>
    await ctx.runMutation(makeFunctionReference<"mutation">("runtime:returnsProxyArgumentsTaken"), {
      a: new Proxy([0], {
        get: (target, key) =>
          key === "map"
            ? (each: (item: unknown, at: number) => unknown) => {
                try {
                  each([answering(() => 9), undefined], 0);
                } catch {}
                return 3;
              }
            : Reflect.get(target, key),
      }),
      b: answering(() => [4]),
    }),
});

const SPECIES = Object.getOwnPropertyDescriptor(Array, Symbol.species);

/** docs/spec/runtime/engine.yaml, Encoded */
const builtinSpecies = (): void => {
  if (SPECIES !== undefined) Object.defineProperty(Array, Symbol.species, SPECIES);
};

const speciesRead = (reads: string[], throws: boolean): unknown[] =>
  Object.defineProperty([0, 1], "constructor", {
    get: () => {
      reads.push("constructor");
      if (throws) throw new Error("constructor read");
      return Array;
    },
  });

export const returnsArraySpeciesArgument = mutationGeneric({
  args: {},
  handler: async (ctx) => {
    const reads: string[] = [];
    const taken = makeFunctionReference<"mutation">("runtime:returnsProxyArgumentsTaken");
    return await each([
      () => ctx.runMutation(taken, { a: speciesRead(reads, true) }),
      () => ctx.db.insert("items", { n: 1, tag: "kept", nested: { b: speciesRead(reads, true) } }),
      async () => [await ctx.runMutation(taken, { a: speciesRead(reads, false) }), reads],
    ]);
  },
});

const objectSpecies = (list: unknown[]): unknown[] =>
  Object.defineProperty(list, "constructor", {
    value: {
      [Symbol.species]: function Species() {
        return {};
      },
    },
  });

export const returnsArraySpeciesMapped = mutationGeneric({
  args: {},
  handler: async (ctx) => {
    builtinSpecies();
    const shrunk = [0, 1];
    Object.defineProperty(shrunk, "constructor", {
      get: () => {
        shrunk.length = 1;
        return Array;
      },
    });
    const jsoned = Object.defineProperty([1], "constructor", {
      value: {
        [Symbol.species]: function Species() {
          return Object.defineProperty([], "toJSON", { value: () => 42 });
        },
      },
    });
    const taken = makeFunctionReference<"mutation">("runtime:returnsProxyArgumentsTaken");
    return await each(
      [
        { shrunk },
        { object: objectSpecies([0, 1]) },
        { nested: objectSpecies([objectSpecies([2]), [3]]) },
        { bigint: objectSpecies([1n]) },
        { bytes: objectSpecies([new ArrayBuffer(2)]) },
        { nan: objectSpecies([Number.NaN]) },
        { jsoned },
      ].map((args) => async () => {
        const answered = await ctx.runMutation(taken, args);
        return JSON.stringify(answered, (_, held: unknown) =>
          typeof held === "bigint"
            ? `${held}n`
            : held instanceof ArrayBuffer
              ? `bytes ${held.byteLength}`
              : Number.isNaN(held)
                ? "NaN"
                : held,
        );
      }),
    );
  },
});

const speciesCounted = async <T>(run: (count: () => number) => Promise<T>): Promise<T> => {
  builtinSpecies();
  const held = Object.getOwnPropertyDescriptor(Array, Symbol.species);
  let count = 0;
  Object.defineProperty(Array, Symbol.species, {
    get: () => {
      count += 1;
      return Array;
    },
    configurable: true,
  });
  try {
    return await run(() => count);
  } finally {
    if (held !== undefined) Object.defineProperty(Array, Symbol.species, held);
  }
};

export const returnsArraySpeciesShaped = mutationGeneric({
  args: {},
  handler: async (ctx) => {
    builtinSpecies();
    const taken = makeFunctionReference<"mutation">("runtime:returnsProxyArgumentsTaken");
    const holed: unknown[] = [];
    holed[1] = 2;
    const observed = Object.defineProperty([{ z: 0, a: 1 }, holed], "constructor", {
      value: {
        [Symbol.species]: function Species() {
          return Object.defineProperty({}, "toJSON", {
            value(this: Record<number, unknown>) {
              return [Object.keys(Object(this[0])), 0 in Object(this[1])];
            },
          });
        },
      },
    });
    return await ctx.runMutation(taken, { observed });
  },
});

export const returnsArraySpeciesProxied = mutationGeneric({
  args: {},
  handler: async (ctx) => {
    builtinSpecies();
    const lied = new Proxy([0, 1], {
      get: (target, key) =>
        key === "constructor"
          ? {
              [Symbol.species]: function Species() {
                return {};
              },
            }
          : Reflect.get(target, key),
    });
    let reads = 0;
    const lengthed = new Proxy([0], {
      get: (target, key) => {
        if (key === "length") return 1n;
        if (key === "constructor") reads += 1;
        return Reflect.get(target, key);
      },
    });
    const taken = makeFunctionReference<"mutation">("runtime:returnsProxyArgumentsTaken");
    const lengths = await ctx.runMutation(taken, { lengthed }).then(
      (sent) => JSON.stringify(sent),
      (error: unknown) => (error instanceof Error ? `threw ${error.name}` : "threw"),
    );
    return [JSON.stringify(await ctx.runMutation(taken, { lied })), lengths, reads];
  },
});

export const returnsArrayMapReplaced = mutationGeneric({
  args: {},
  handler: async (ctx) => {
    builtinSpecies();
    const { map } = Array.prototype;
    Object.defineProperty(Array.prototype, "map", {
      value: () => [9],
      writable: true,
      configurable: true,
    });
    try {
      return await ctx.runMutation(
        makeFunctionReference<"mutation">("runtime:returnsProxyArgumentsTaken"),
        { a: [1, 2] },
      );
    } finally {
      Object.defineProperty(Array.prototype, "map", {
        value: map,
        writable: true,
        configurable: true,
      });
    }
  },
});

export const returnsArrayMapStored = mutationGeneric({
  args: {},
  handler: async (ctx) => {
    builtinSpecies();
    const { map } = Array.prototype;
    Object.defineProperty(Array.prototype, "map", {
      value: function (this: unknown[]) {
        return [this.length];
      },
      writable: true,
      configurable: true,
    });
    let id;
    try {
      id = await ctx.db.insert("items", { n: 1, tag: "mapped", nested: { b: [1, 2, 3] } });
    } finally {
      Object.defineProperty(Array.prototype, "map", {
        value: map,
        writable: true,
        configurable: true,
      });
    }
    return (await ctx.db.get(id))?.nested;
  },
});

export const returnsPagedReadOnce = queryGeneric({
  args: {},
  handler: async (ctx) => {
    let cursor = 0;
    let bytes = 0;
    const options = {
      numItems: 2,
      get cursor() {
        cursor += 1;
        return cursor === 1 ? null : "next";
      },
      get maximumBytesRead() {
        bytes += 1;
        return bytes === 1 ? 100_000 : 200;
      },
    };
    const page = await ctx.db.query("items").paginate(options);
    return { listed: Array.isArray(page.page), cursor, bytes };
  },
});

const pushless = <T>(call: () => T): T => {
  const { push } = Array.prototype;
  Object.defineProperty(Array.prototype, "push", {
    value: function (this: unknown[]) {
      return this.length;
    },
    writable: true,
    configurable: true,
  });
  try {
    return call();
  } finally {
    Object.defineProperty(Array.prototype, "push", {
      value: push,
      writable: true,
      configurable: true,
    });
  }
};

export const returnsPatchUnsetPushed = mutationGeneric({
  args: {},
  handler: async (ctx) => {
    const id = await ctx.db.insert("items", { n: 1, tag: "kept" });
    await pushless(() => ctx.db.patch(id, { tag: undefined }));
    return (await ctx.db.get(id))?.tag ?? null;
  },
});

const sharing = <T>(shared: unknown[], call: () => T): T => {
  const { map } = Array.prototype;
  Object.defineProperty(Array.prototype, "map", {
    value: () => shared,
    writable: true,
    configurable: true,
  });
  try {
    return call();
  } finally {
    Object.defineProperty(Array.prototype, "map", {
      value: map,
      writable: true,
      configurable: true,
    });
  }
};

export const returnsQueuedShared = mutationGeneric({
  args: {},
  handler: async (ctx) => {
    const shared = [3];
    const ahead = ctx.runQuery(makeFunctionReference<"query">("runtime:returnsLargeTaken"), {});
    const [inserted, nested] = sharing(shared, () => [
      ctx.db.insert("items", { n: 1, tag: "queued", nested: { b: [1] } }),
      ctx.runMutation(makeFunctionReference<"mutation">("runtime:returnsProxyArgumentsTaken"), {
        b: [1],
      }),
    ]);
    shared[0] = 7;
    await ahead;
    const id = await inserted;
    return { stored: (await ctx.db.get(id))?.nested ?? null, nested: await nested };
  },
});

export const returnsArrayPushStored = mutationGeneric({
  args: {},
  handler: async (ctx) => {
    builtinSpecies();
    const inserted = pushless(() =>
      ctx.db.insert("items", { n: 1, tag: "pushed", nested: { b: [1, 2, 3] } }),
    );
    return (await ctx.db.get(await inserted))?.nested;
  },
});

export const returnsArraySpeciesJoined = mutationGeneric({
  args: {},
  handler: async () => {
    Object.defineProperty(Array, Symbol.species, { get: () => Array, configurable: true });
    return { proxied: new Proxy([1], {}), list: [2, [3]] };
  },
});

export const returnsArraySpeciesCounted = mutationGeneric({
  args: {},
  handler: async (ctx) =>
    await speciesCounted(async (count) => {
      await ctx.db.insert("items", { n: 1, tag: "kept", nested: { b: [1, 2, 3] } });
      return await ctx.runMutation(
        makeFunctionReference<"mutation">("runtime:returnsProxyArgumentsTaken"),
        {
          a: [1, 2, 3],
          c: objectSpecies([[4, 5]]),
          b: {
            get count() {
              return count();
            },
          },
        },
      );
    }),
});

export const returnsArraySpecies = mutationGeneric({
  args: {},
  handler: async () => ({ list: speciesRead([], true) }),
});

export const returnsProxyPatched = mutationGeneric({
  args: {},
  handler: async (ctx) => {
    const id = await ctx.db.insert("items", { n: 1, tag: "kept", nested: { b: [0] } });
    await ctx.db.patch(id, { tag: undefined, nested: answering(() => ({ b: [2] })) });
    const row = await ctx.db.get(id);
    return { tag: row?.tag ?? null, nested: row?.nested ?? null };
  },
});

export const returnsProxyPrototypes = mutationGeneric({
  args: {},
  handler: async () => {
    const read: string[] = [];
    const logged = (name: string, held: object): unknown =>
      new Proxy(held, {
        getPrototypeOf: (target) => {
          read.push(name);
          return Reflect.getPrototypeOf(target);
        },
      });
    return [logged("array", [1]), logged("object", { a: 1 }), read];
  },
});

export const returnsProxyMalformed = mutationGeneric({
  args: {},
  handler: async () => ({ list: answering(() => ({ $integer: "malformed" })) }),
});

export const returnsProxyItemThrown = mutationGeneric({
  args: {},
  handler: async () => {
    const reads: string[] = [];
    const item = {
      get n() {
        reads.push("n");
        throw new TypeError(`read ${reads.length} times`);
      },
    };
    return { list: new Proxy([1, new Proxy([item], {})], {}) };
  },
});

export const returnsProxyInterleaved = mutationGeneric({
  args: {},
  handler: async () => {
    const read: string[] = [];
    const item = (at: number) => ({
      get n() {
        read.push(`n of ${at}`);
        return at;
      },
    });
    const list = new Proxy([item(0), item(1)], {
      get: (target, key) => {
        read.push(String(key));
        return Reflect.get(target, key);
      },
    });
    return [new Proxy([list], {}), read];
  },
});

export const returnsProxyItemInvalid = mutationGeneric({
  args: {},
  handler: async () => ({
    list: new Proxy([undefined, 2], {
      get: (target, key) => {
        if (key === "1") throw new Error("read past an item Convex refuses");
        return Reflect.get(target, key);
      },
    }),
  }),
});

export const returnsProxyThrown = mutationGeneric({
  args: {},
  handler: async () => ({
    list: new Proxy([1], {
      getPrototypeOf: () => {
        throw new Error("its prototype was read");
      },
    }),
  }),
});

export const returnsProxyObjectThrown = mutationGeneric({
  args: {},
  handler: async () => ({
    held: new Proxy(
      {},
      {
        getPrototypeOf: () => {
          throw new Error("its prototype was read");
        },
      },
    ),
  }),
});

export const returnsProxyRevoked = mutationGeneric({
  args: {},
  handler: async () => {
    const { proxy, revoke } = Proxy.revocable([1], {});
    revoke();
    return { list: proxy };
  },
});

export const returnsUndefinedElement = queryGeneric({
  args: {},
  handler: async () => ({ list: [1, undefined] }),
});

// docs/spec/runtime/engine.yaml, Returned
export const returnGrownByGetter = queryGeneric({
  args: {},
  handler: async () => {
    const result: Record<string, unknown> = { a: 1, inner: null };
    Object.setPrototypeOf(result, null);
    Object.setPrototypeOf(result, Object.prototype);
    result.inner = {
      get grow() {
        for (let i = 0; i < 20; i++) result[`n${i}`] = i;
        return "grew";
      },
    };
    return result;
  },
});

export const globalObject = query(() => [
  typeof Reflect.get(globalThis, "global"),
  Reflect.get(globalThis, "self") === globalThis,
  Object.prototype.toString.call(globalThis),
  typeof Reflect.get(globalThis, "navigator"),
  typeof Reflect.get(globalThis, "window"),
  typeof Reflect.get(globalThis, "require"),
  typeof Reflect.get(globalThis, "Buffer"),
  typeof Reflect.get(globalThis, "Deno"),
  typeof Reflect.get(globalThis, "process"),
  typeof Reflect.get(globalThis, "console"),
]);

// docs/spec/runtime/globals.yaml, Wasm
export const globalNames = query(() =>
  Object.getOwnPropertyNames(globalThis)
    .filter((name) => name !== "Convex" && name !== "WebAssembly")
    .sort(),
);

export const consoleLines = queryGeneric({
  args: {},
  handler: async () => {
    console.log("hello", { a: 1, b: [1, 2] }, 3, "four");
    console.info("info");
    console.warn("warn", new Error("x").message);
    console.error("error", null, undefined, true);
    console.debug("debug");
    console.log(new Map([["k", 1]]), new Set([1]), [1, [2, [3, [4, [5]]]]]);
    console.log("%s and %d", "fmt", 7);
    return answer(Object.keys(console).sort());
  },
});

export const processEnv = query(() => [
  typeof process.env,
  process.env.CONVEX_GATE_UNSET,
  Object.keys(process),
]);

export const weakReferences = query(() => {
  const target = {};
  const ref = new WeakRef(target);
  const registry = new FinalizationRegistry(() => {
    throw new Error("FinalizationRegistry callback called");
  });
  registry.register(target, "held", target);
  return [
    ref.deref() === target,
    registry.unregister(target),
    registry.unregister(target),
    Object.prototype.toString.call(ref),
    Object.prototype.toString.call(registry),
    WeakRef.length,
    FinalizationRegistry.length,
  ];
});

export const actionTimers = actionGeneric({
  args: {},
  handler: async () => {
    const log: string[] = [];
    let finish = (): void => {};
    const finished = new Promise<void>((resolve) => {
      finish = resolve;
    });
    setTimeout(() => log.push("t0"), 0);
    setTimeout(() => log.push("t0b"), 0);
    const id = setInterval(() => {
      log.push("i");
      if (log.filter((x) => x === "i").length === 3) {
        clearInterval(id);
        setTimeout(() => {
          log.push("t20");
          finish();
        }, 20);
      }
    }, 5);
    const cleared = setTimeout(() => log.push("never"), 1);
    clearTimeout(cleared);
    void Promise.resolve().then(() => log.push("micro"));
    await finished;
    return answer([log, typeof id]);
  },
});
