// What Convex's runtime does around a handler: the refusals a query or mutation meets, how a run
// fails, the global object's shape, and the console's lines.
import { actionGeneric, mutationGeneric, queryGeneric } from "convex/server";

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
    // eslint-disable-next-line @typescript-eslint/no-implied-eval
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
      // An endless loop, which Convex ends at its execution limit.
    }
  },
});

export const endlessLoopCaught = queryGeneric({
  args: {},
  handler: async () => {
    try {
      for (;;) {
        // An endless loop, which no catch outlives.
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

// The result's prototype set away and back leaves its shape its own, which a getter read while the
// result encodes then grows.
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

// A device runs no WebAssembly (`docs/spec/runtime/globals.yaml`, Wasm).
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
