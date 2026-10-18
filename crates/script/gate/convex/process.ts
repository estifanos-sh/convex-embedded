// `process` as Convex's runtime defines it (`udf-runtime/src/setup.ts` `setupMisc`): an object
// whose one key is `env`, a proxy that reads each variable when it is asked for.
import { each, query } from "./lib.ts";

export const shape = query(() => {
  const found = Object.getOwnPropertyDescriptor(globalThis, "process");
  const env = Object.getOwnPropertyDescriptor(process, "env");
  return [
    [found?.enumerable, found?.writable, found?.configurable],
    [env?.enumerable, env?.writable, env?.configurable],
    Object.keys(process),
    Object.getPrototypeOf(process) === Object.prototype,
    Object.prototype.toString.call(process),
    Object.prototype.toString.call(process.env),
    typeof process.env,
    Object.getPrototypeOf(process.env) === Object.prototype,
    Object.keys(process.env),
    JSON.stringify(process.env),
    JSON.stringify(process),
    Object.keys(globalThis).includes("process"),
  ];
});

export const variables = query(() => [
  process.env.CONVEX_GATE_UNSET,
  process.env._,
  "CONVEX_GATE_UNSET" in process.env,
  typeof process.env.inspect,
  typeof process.env.inspect === "function"
    ? Reflect.apply(process.env.inspect, process.env, [])
    : null,
  process.env.NODE_ENV,
  Reflect.get(process.env, Symbol.toStringTag),
  Reflect.get(process.env, Symbol.iterator),
  typeof Reflect.get(process.env, "toString"),
  typeof Reflect.get(process.env, "hasOwnProperty"),
  typeof Reflect.get(process.env, "__proto__"),
  `${String(Reflect.get(process.env, "constructor"))}`,
]);

export const writes = query(() => {
  const env = process.env;
  env.CONVEX_GATE_WRITTEN = "set";
  const symbol = Symbol("s");
  Reflect.set(env, symbol, 1);
  const read = [
    env.CONVEX_GATE_WRITTEN,
    Object.keys(env),
    "CONVEX_GATE_WRITTEN" in env,
    Reflect.get(env, symbol),
    delete env.CONVEX_GATE_WRITTEN,
    Object.keys(env),
  ];
  return read;
});

export const names = query(() =>
  each([
    () => process.env[""],
    () => process.env["1A"],
    () => process.env["a-b"],
    () => process.env["é"],
    () => process.env["A".repeat(256)],
    () => process.env["A".repeat(257)],
    () => process.env["-".repeat(300)],
    () => process.env.__proto__,
    () => Reflect.get(process.env, "constructor"),
  ]),
);

export const replaced = query(() => {
  const original = process;
  Reflect.set(globalThis, "process", { env: { A: "1" } });
  const swapped = process.env.A;
  Reflect.set(globalThis, "process", original);
  return [swapped, process === original];
});

export const coercions = query(() =>
  each([
    () => `${String(process.env)}`,
    () => Object.entries(process.env),
    () => ({ ...process.env }),
    () => Object.getOwnPropertyNames(process.env),
    () => Object.isExtensible(process.env),
    () => process.env.toString(),
  ]),
);
