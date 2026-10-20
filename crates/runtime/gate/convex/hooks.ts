// `AsyncLocalStorage` and `AsyncResource` as Convex's runtime defines them
// (`udf-runtime/src/04_async_hooks.ts`), over the continuation data a promise job keeps: a store
// survives awaits and timers, nests, is disabled and snapshotted, and never leaks between runs.
import { actionGeneric, queryGeneric } from "convex/server";
import * as hooks from "node:async_hooks";

import { answer, each, query } from "./lib.ts";

type Callback = (...args: any[]) => any;

/** The classes as an application's untyped code meets them (Convex's own test declares them so). */
interface Storage<T> {
  run<R>(store: T, callback: (...args: any[]) => R, ...args: any[]): R;
  exit<R>(callback: (...args: any[]) => R, ...args: any[]): R;
  getStore(): T | undefined;
  enterWith(store: T): void;
  disable(): void;
}

interface Resource {
  readonly type: string;
  runInAsyncScope<R>(fn: (...args: any[]) => R, thisArg?: any, ...args: any[]): R;
  bind<F extends Callback>(fn: F, thisArg?: any): F;
}

const AsyncLocalStorage = hooks.AsyncLocalStorage as unknown as {
  new <T = unknown>(): Storage<T>;
  readonly name: string;
  readonly length: number;
  readonly prototype: object;
  bind<F extends Callback>(fn: F): F;
  snapshot(): <R>(fn: (...args: any[]) => R, ...args: any[]) => R;
};

const AsyncResource = hooks.AsyncResource as unknown as {
  new (type: string, options?: { triggerAsyncId?: number } | number): Resource;
  readonly name: string;
  readonly length: number;
  readonly prototype: object;
  bind<F extends Callback>(fn: F, type?: string, thisArg?: any): F;
};

// Made at its first use: the gate reads the rows by importing this module in Node, whose global
// object has no `AsyncLocalStorage`.
let shared: Storage<string> | undefined;
const leaking = (): Storage<string> => (shared ??= new AsyncLocalStorage<string>());

export const shape = query(() => [
  [AsyncLocalStorage, AsyncResource].map((type) => {
    const found = Object.getOwnPropertyDescriptor(globalThis, type.name);
    return [
      type.name,
      type.length,
      [found?.enumerable, found?.writable, found?.configurable],
      Object.getOwnPropertyNames(type.prototype).sort(),
      Object.getOwnPropertyNames(type).sort(),
    ];
  }),
  Object.prototype.toString.call(new AsyncLocalStorage()),
  Object.keys(new AsyncLocalStorage()),
  Object.keys(new AsyncResource("t")),
  new AsyncResource("t").type,
  Reflect.get(globalThis, "AsyncLocalStorage") === AsyncLocalStorage,
  Reflect.get(globalThis, "AsyncResource") === AsyncResource,
]);

export const runAndNest = query(() => {
  const als = new AsyncLocalStorage<number>();
  const other = new AsyncLocalStorage<string>();
  const seen: unknown[] = [als.getStore()];
  const returned = als.run(
    1,
    (a: string, b: number) => {
      seen.push(als.getStore(), a, b);
      als.run(2, () => {
        seen.push(als.getStore());
        other.run("x", () => seen.push(als.getStore(), other.getStore()));
        seen.push(other.getStore());
      });
      seen.push(als.getStore());
      seen.push(als.exit((c: number) => [als.getStore(), c], 9));
      seen.push(als.getStore());
      return "returned";
    },
    "arg",
    2,
  );
  seen.push(als.getStore(), returned);
  try {
    als.run(5, () => {
      throw new Error("inside");
    });
  } catch {
    seen.push(als.getStore());
  }
  const objects = new AsyncLocalStorage<object>();
  const same = { s: 1 };
  objects.run(same, () => objects.run(same, () => seen.push(objects.getStore() === same)));
  return seen;
});

export const acrossAwaits = actionGeneric({
  args: {},
  handler: async () => {
    const als = new AsyncLocalStorage<{ user: string }>();
    const seen: unknown[] = [];
    await als.run({ user: "a" }, async () => {
      seen.push(als.getStore());
      await Promise.resolve();
      seen.push(als.getStore());
      await new Promise((resolve) => setTimeout(resolve, 5));
      seen.push(als.getStore());
      await null;
      seen.push(als.getStore());
    });
    seen.push(als.getStore());
    const results: number[] = [];
    const task = (id: number, delay: number): Promise<void> =>
      als.run({ user: String(id) }, async () => {
        await new Promise((resolve) => setTimeout(resolve, delay));
        results.push(Number(als.getStore()?.user));
      });
    await Promise.all([task(1, 15), task(2, 10), task(3, 5)]);
    seen.push(results);
    return answer(seen);
  },
});

export const acrossThen = queryGeneric({
  args: {},
  handler: async () => {
    const als = new AsyncLocalStorage<string>();
    const seen: unknown[] = [];
    const settled = Promise.resolve(1);
    let later: Promise<unknown> = Promise.resolve();
    als.run("then", () => {
      later = settled.then(() => seen.push(["then", als.getStore()]));
    });
    let resolve = (): void => {};
    const pending = new Promise<void>((r) => {
      resolve = r;
    });
    let waited: Promise<unknown> = Promise.resolve();
    als.run("registered", () => {
      waited = pending.then(() => seen.push(["registered", als.getStore()]));
    });
    als.run("resolver", () => resolve());
    await Promise.all([later, waited]);
    const thenable = { then: (ok: (v: unknown) => void) => ok(als.getStore()) };
    seen.push(["thenable", await als.run("thenable", () => Promise.resolve(thenable))]);
    seen.push(["after", als.getStore()]);
    return answer(seen);
  },
});

export const enterWith = queryGeneric({
  args: {},
  handler: async () => {
    const als = new AsyncLocalStorage<string>();
    const seen: unknown[] = [];
    await als.run("initial", async () => {
      als.enterWith("entered");
      seen.push(als.getStore());
      await Promise.resolve();
      seen.push(als.getStore());
    });
    seen.push(als.getStore());
    return answer(seen);
  },
});

export const disable = query(() => {
  const als = new AsyncLocalStorage<string>();
  const seen: unknown[] = [];
  als.run("value", () => {
    als.disable();
    seen.push(als.getStore());
    als.run("inner", () => seen.push(als.getStore()));
    seen.push(als.getStore());
    als.disable();
    als.disable();
    seen.push(als.getStore());
  });
  seen.push(als.getStore());
  als.disable();
  als.enterWith("re-enabled");
  seen.push(als.getStore());
  als.exit(() => seen.push(als.getStore()));
  return seen;
});

export const snapshots = query(() => {
  const als = new AsyncLocalStorage<string>();
  let snapshot: (<R>(fn: (...args: unknown[]) => R, ...args: unknown[]) => R) | undefined;
  let bound: ((x: number) => unknown) | undefined;
  als.run("snapshot", () => {
    snapshot = AsyncLocalStorage.snapshot();
    bound = AsyncLocalStorage.bind((x: number) => [als.getStore(), x]);
  });
  return [
    als.getStore(),
    snapshot?.((x: unknown) => [als.getStore(), x], 21),
    bound?.(2),
    als.getStore(),
    AsyncLocalStorage.snapshot()(() => als.getStore()),
  ];
});

export const resources = query(() => {
  const als = new AsyncLocalStorage<string>();
  let resource: Resource | undefined;
  als.run("resource", () => {
    resource = new AsyncResource("TestResource", { triggerAsyncId: 1 });
  });
  const self = { name: "self" };
  const bound = resource?.bind(function (this: unknown, x: number) {
    return [als.getStore(), x, this === self];
  }, self);
  const unboundThis = resource?.bind(function (this: unknown) {
    return this === undefined ? "undefined" : typeof this;
  });
  const staticBound = AsyncResource.bind(function namedFn() {
    return als.getStore();
  });
  return [
    resource?.type,
    resource?.runInAsyncScope(
      function (this: unknown, a: number, b: number) {
        return [als.getStore(), a + b, this === self];
      },
      self,
      1,
      2,
    ),
    bound?.(3),
    unboundThis?.(),
    als.run("later", () => staticBound()),
    als.getStore(),
    new AsyncResource("t", 5).type,
  ];
});

export const refusals = query(() =>
  each([
    () => Reflect.construct(AsyncResource, [1]),
    () => Reflect.construct(AsyncResource, [undefined]),
    () => Reflect.apply(AsyncLocalStorage.bind, AsyncLocalStorage, [1]),
    () => Reflect.apply(Reflect.get(new AsyncResource("t"), "bind"), new AsyncResource("t"), [1]),
    () => Reflect.apply(AsyncResource.bind, AsyncResource, [1]),
  ]),
);

export const leakFirst = queryGeneric({
  args: {},
  handler: async () => {
    const before = leaking().getStore();
    leaking().enterWith("leaked");
    return answer([before, leaking().getStore()]);
  },
});

export const leakSecond = queryGeneric({
  args: {},
  handler: async () => answer(leaking().getStore()),
});

export const leakInAction = actionGeneric({
  args: {},
  handler: async () => {
    const before = leaking().getStore();
    leaking().enterWith("action");
    await new Promise((resolve) => setTimeout(resolve, 1));
    return answer([before, leaking().getStore()]);
  },
});

export const promisesNative = query(() =>
  [Promise.prototype.then, Promise.prototype.catch, Promise.prototype.finally, Promise].map((fn) =>
    Function.prototype.toString.call(fn),
  ),
);
