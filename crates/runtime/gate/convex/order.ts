// Microtask and job order, as Convex's V8 runs them, and a database read's place in it: Convex
// settles a run's async syscalls in one batch after the microtasks queued before them drain.
import { queryGeneric } from "convex/server";

import { answer, query, ticks } from "./lib.ts";

export const thenAndAwait = query(() =>
  ticks((log) => {
    Promise.resolve().then(() => log.push("then"));
    (async () => {
      await null;
      log.push("await");
    })();
    Promise.resolve()
      .then(() => {})
      .then(() => log.push("then2"));
    log.push("sync");
  }),
);

export const queueMicrotaskAbsent = query(() => [typeof Reflect.get(globalThis, "queueMicrotask")]);

export const nativeAgainstThenable = query(() =>
  ticks((log) => {
    (async () => {
      await Promise.resolve();
      log.push("native");
    })();
    (async () => {
      await { then: (resolve: () => void) => resolve() };
      log.push("thenable");
    })();
    (async () => {
      await null;
      log.push("value");
    })();
  }),
);

export const asyncReturnOfPromise = query(() =>
  ticks((log) => {
    (async () => Promise.resolve("returned"))().then((v) => log.push(v));
    Promise.resolve()
      .then(() => log.push("1"))
      .then(() => log.push("2"))
      .then(() => log.push("3"));
  }),
);

export const allAndRejections = query(() =>
  ticks((log) => {
    Promise.all([1, Promise.resolve(2)]).then((v) => log.push(`all ${v.join(",")}`));
    Promise.reject(new Error("r")).catch(() => log.push("caught"));
    Promise.resolve().then(() => log.push("then"));
  }),
);

export const nestedAsync = query(() =>
  ticks((log) => {
    const inner = async (name: string) => {
      await null;
      log.push(`${name} inner`);
      return name;
    };
    const outer = async (name: string) => {
      const v = await inner(name);
      log.push(`${v} outer`);
    };
    void outer("a");
    void outer("b");
    log.push("sync");
  }),
);

export const settledBesideReactions = query(() =>
  ticks((log) => {
    const p = Promise.resolve(1);
    p.then(() => log.push("then"));
    (async () => {
      await p;
      log.push("await");
    })();
    p.then(() => log.push("then2"));
  }),
);

export const awaitRejected = query(() =>
  ticks((log) => {
    const rejected = Promise.reject(new Error("x"));
    (async () => {
      try {
        await rejected;
      } catch (e) {
        log.push(`caught ${e instanceof Error ? e.message : ""}`);
      }
    })();
    Promise.resolve().then(() => log.push("then"));
    (async () => {
      await 1;
      log.push("value");
    })();
  }),
);

export const promiseSubclass = query(() =>
  ticks((log) => {
    class Later<T> extends Promise<T> {}
    (async () => {
      await Later.resolve(1);
      log.push("subclass");
    })();
    (async () => {
      await Promise.resolve(1);
      log.push("native");
    })();
  }),
);

export const constructorReadOnce = query(() =>
  ticks((log) => {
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
);

export const thenableAndPlain = query(() =>
  ticks((log) => {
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
);

/** A read settles after every microtask queued before it, in one batch with its siblings. */
export const readAfterMicrotasks = queryGeneric({
  args: {},
  handler: async (ctx) => {
    const log: string[] = [];
    Promise.resolve()
      .then(() => log.push("1"))
      .then(() => log.push("2"))
      .then(() => log.push("3"))
      .then(() => log.push("4"));
    const first = ctx.db
      .query("nothing")
      .first()
      .then(() => log.push("first read"));
    const second = ctx.db
      .query("nothing")
      .first()
      .then(() => log.push("second read"));
    log.push("sync");
    await Promise.all([first, second]);
    log.push("both");
    return answer(log);
  },
});
