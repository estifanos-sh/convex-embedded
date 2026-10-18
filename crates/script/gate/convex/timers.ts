// `setTimeout`, `setInterval`, `clearTimeout` and `clearInterval` as Convex's runtime defines them
// (`udf-runtime/src/02_timers.ts`): an action's timers wake in deadline order with their
// arguments, ids are numbers never reused, a cleared timer never runs, and a query or mutation
// that starts one fails.
import { actionGeneric, mutationGeneric, queryGeneric } from "convex/server";

import { answer, caught, query } from "./lib.ts";

const sleep = (ms: number): Promise<void> =>
  new Promise((resolve) => {
    setTimeout(resolve, ms);
  });

/** A promise that settles once `count` calls of its `done` have been made. */
const counted = (count: number) => {
  let done = (): void => {};
  let calls = 0;
  const promise = new Promise<void>((resolve) => {
    done = () => {
      calls += 1;
      if (calls === count) resolve();
    };
  });
  return { promise, done: () => done() };
};

export const shape = query(() =>
  ["setTimeout", "setInterval", "clearTimeout", "clearInterval"].map((name) => {
    const found = Object.getOwnPropertyDescriptor(globalThis, name);
    const value: unknown = found?.value;
    return [
      name,
      found?.enumerable,
      found?.writable,
      found?.configurable,
      typeof value === "function" ? [value.name, value.length, "prototype" in value] : typeof value,
    ];
  }),
);

export const ids = actionGeneric({
  args: {},
  handler: async () => {
    const first = setTimeout(() => {}, 0);
    const second = setInterval(() => {}, 1);
    const third = setTimeout(() => {}, 0);
    clearInterval(second);
    clearTimeout(undefined);
    Reflect.apply(clearTimeout, undefined, [null]);
    Reflect.apply(clearTimeout, undefined, ["x"]);
    clearInterval(third);
    clearTimeout(first);
    const seen = new Set<number>();
    for (let i = 0; i < 100; i += 1) {
      const id = setTimeout(() => {
        throw new Error("cleared timer ran");
      }, 0);
      seen.add(Number(id));
      clearTimeout(id);
    }
    await sleep(5);
    return answer([
      typeof first,
      Number.isInteger(first),
      Number(first) > 0,
      Number(second) - Number(first),
      Number(third) - Number(second),
      seen.size,
    ]);
  },
});

export const argumentsAndOrder = actionGeneric({
  args: {},
  handler: async () => {
    const { promise, done } = counted(4);
    let log = "";
    const logger = (s: string): void => {
      log += s;
      done();
    };
    setTimeout(logger, 50, "2");
    setTimeout(logger, 50, "3");
    setTimeout(logger, 0, "1");
    setTimeout(logger, 100, "4");
    await promise;
    const seen: unknown[] = [];
    await new Promise<void>((resolve) => {
      setTimeout(
        (...args: unknown[]) => {
          seen.push(args);
          resolve();
        },
        1,
        "a",
        2,
        undefined,
      );
    });
    return answer([log, seen]);
  },
});

export const delays = actionGeneric({
  args: {},
  handler: async () => {
    const log: string[] = [];
    const at = (label: string, delay: unknown): void => {
      Reflect.apply(setTimeout, undefined, [() => log.push(label), delay]);
    };
    at("30", 30);
    at("string 20", "20");
    at("negative", -5);
    at("NaN", Number.NaN);
    at("undefined", undefined);
    at("object 10", { valueOf: () => 10 });
    at("fraction 15.9", 15.9);
    at("null", null);
    at("empty string", "");
    at("true", true);
    at("array 25", [25]);
    await sleep(60);
    return answer(log);
  },
});

export const delayThrows = actionGeneric({
  args: {},
  handler: async () => {
    const out: unknown[] = [];
    for (const delay of [
      Symbol("s"),
      1n,
      {
        valueOf: () => {
          throw new RangeError("no number");
        },
      },
    ]) {
      try {
        out.push(typeof Reflect.apply(setTimeout, undefined, [() => {}, delay]));
      } catch (error) {
        out.push(caught(error));
      }
    }
    return answer(out);
  },
});

export const clearing = actionGeneric({
  args: {},
  handler: async () => {
    const log: string[] = [];
    const t1 = setTimeout(() => log.push("t1"), 50);
    const t2 = setTimeout(() => log.push("t2"), 50);
    const t3 = setTimeout(() => log.push("t3"), 10);
    clearTimeout(t1);
    clearTimeout(t1);
    setTimeout(() => {
      clearTimeout(t2);
      log.push("cleared t2");
    }, 20);
    setTimeout(() => {
      clearTimeout(t3);
      log.push("cleared t3 after it ran");
    }, 30);
    const interval = setInterval(() => log.push("interval"), 15);
    setTimeout(() => clearTimeout(interval), 40);
    const self = setTimeout(() => {
      log.push("self");
      clearTimeout(self);
    }, 5);
    await sleep(80);
    return answer(log);
  },
});

export const intervals = actionGeneric({
  args: {},
  handler: async () => {
    const log: string[] = [];
    let count = 0;
    const id = setInterval(
      (tag: string) => {
        count += 1;
        log.push(`${tag}${count}`);
        if (count === 3) clearInterval(id);
      },
      10,
      "i",
    );
    let zero = 0;
    const fast = setInterval(() => {
      zero += 1;
      if (zero === 4) clearTimeout(fast);
    }, 0);
    await sleep(100);
    return answer([log, zero]);
  },
});

export const microtaskOrder = actionGeneric({
  args: {},
  handler: async () => {
    let s = "";
    const { promise, done } = counted(1);
    s += "0";
    setTimeout(() => {
      s += "4";
      setTimeout(() => (s += "A"));
      void Promise.resolve()
        .then(() => {
          setTimeout(() => {
            s += "B";
            done();
          });
        })
        .then(() => {
          s += "5";
        });
    });
    setTimeout(() => (s += "6"));
    void Promise.resolve().then(() => (s += "2"));
    void Promise.resolve().then(() =>
      setTimeout(() => {
        s += "7";
        void Promise.resolve()
          .then(() => (s += "8"))
          .then(() => {
            s += "9";
          });
      }),
    );
    void Promise.resolve().then(() => Promise.resolve().then(() => (s += "3")));
    s += "1";
    await promise;
    let t = "";
    const both = counted(2);
    setTimeout(() => {
      void Promise.resolve().then(() => {
        t += "con";
        both.done();
      });
    });
    setTimeout(() => {
      t += "vex";
      both.done();
    });
    await both.promise;
    return answer([s, t]);
  },
});

export const callbackThrows = actionGeneric({
  args: {},
  handler: async () => {
    const { promise, done } = counted(1);
    try {
      setTimeout(() => {
        done();
        throw new Error("thrown within setTimeout");
      });
      await promise;
    } catch {
      return answer("caught");
    }
    await sleep(5);
    return answer("returned");
  },
});

export const dangling = actionGeneric({
  args: {},
  handler: async () => {
    setTimeout(() => {
      throw new Error("dangling timer ran");
    }, 10_000);
    setInterval(() => {}, 1);
    return answer("returned");
  },
});

export const stringHandler = actionGeneric({
  args: {},
  handler: async () => {
    try {
      Reflect.apply(setTimeout, undefined, ["1 + 1", 0]);
      return answer("scheduled");
    } catch (error) {
      return answer(caught(error));
    }
  },
});

export const thisInCallback = actionGeneric({
  args: {},
  handler: async () => {
    let seen: unknown = "unset";
    setTimeout(function (this: unknown) {
      seen = this === undefined ? "undefined" : this === globalThis ? "global" : typeof this;
    }, 0);
    await sleep(5);
    return answer(seen);
  },
});

export const caughtInQuery = queryGeneric({
  args: {},
  handler: async () => {
    try {
      setTimeout(() => {}, 0);
    } catch {
      return answer("caught");
    }
    return answer("not thrown");
  },
});

export const intervalInMutation = mutationGeneric({
  args: {},
  handler: async () => {
    const id = setInterval(() => {}, 5);
    return answer(typeof id);
  },
});

export const clearInQuery = query(() => {
  clearTimeout(1);
  clearInterval(2);
  return "cleared";
});

export const stringHandlerInQuery = queryGeneric({
  args: {},
  handler: async () => {
    try {
      Reflect.apply(setTimeout, undefined, ["1"]);
    } catch (error) {
      return answer(caught(error));
    }
    return answer("scheduled");
  },
});
