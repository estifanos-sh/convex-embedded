// The shape of every global Convex's udf-runtime defines, read generically: each own property's
// kind and attributes, the name and length of each function, how a class is constructed and called,
// and what each prototype member does on a receiver that is not an instance.
import { portable, query } from "./lib.ts";

const LANGUAGE = new Set([
  "Object",
  "Function",
  "Array",
  "Number",
  "parseFloat",
  "parseInt",
  "Infinity",
  "NaN",
  "undefined",
  "Boolean",
  "String",
  "Symbol",
  "Date",
  "Promise",
  "RegExp",
  "Error",
  "AggregateError",
  "EvalError",
  "RangeError",
  "ReferenceError",
  "SyntaxError",
  "TypeError",
  "URIError",
  "globalThis",
  "JSON",
  "Math",
  "Intl",
  "ArrayBuffer",
  "Atomics",
  "Uint8Array",
  "Int8Array",
  "Uint16Array",
  "Int16Array",
  "Uint32Array",
  "Int32Array",
  "Float16Array",
  "Float32Array",
  "Float64Array",
  "Uint8ClampedArray",
  "BigUint64Array",
  "BigInt64Array",
  "DataView",
  "Map",
  "BigInt",
  "Set",
  "WeakMap",
  "WeakSet",
  "Proxy",
  "Reflect",
  "FinalizationRegistry",
  "WeakRef",
  "decodeURI",
  "decodeURIComponent",
  "encodeURI",
  "encodeURIComponent",
  "escape",
  "unescape",
  "eval",
  "isFinite",
  "isNaN",
  "console",
  "Iterator",
  "SharedArrayBuffer",
  "WebAssembly",
  "Convex",
  "Temporal",
  "SuppressedError",
  "DisposableStack",
  "AsyncDisposableStack",
  "Math",
]);

/** Classes whose misuse on a foreign receiver V8 words by the private names of Convex's bundle. */
const NO_RECEIVERS = new Set(["Headers", "DOMException"]);

const kind = (descriptor: PropertyDescriptor): string => {
  const flags = `${descriptor.enumerable ? "e" : "-"}${descriptor.configurable ? "c" : "-"}`;
  if ("value" in descriptor) {
    const value: unknown = descriptor.value;
    const type = typeof value;
    const writable = descriptor.writable ? "w" : "-";
    if (type === "function") {
      const fn = value as Function;
      return `fn ${writable}${flags} ${fn.name}/${fn.length}`;
    }
    if (type === "object" && value !== null) return `obj ${writable}${flags}`;
    return `${type} ${writable}${flags} ${String(value)}`;
  }
  const get = descriptor.get;
  const set = descriptor.set;
  return `acc ${flags} ${get === undefined ? "-" : `get:${get.name}/${get.length}`} ${set === undefined ? "-" : `set:${set.name}/${set.length}`}`;
};

const members = (target: object): string[] =>
  Reflect.ownKeys(target)
    .map((key) => {
      const descriptor = Object.getOwnPropertyDescriptor(target, key);
      return `${String(key)}: ${descriptor === undefined ? "?" : kind(descriptor)}`;
    })
    .sort();

const attempt = (probe: () => unknown): string => {
  try {
    const value = probe();
    if (value instanceof Promise) {
      value.catch(() => undefined);
      return "promise";
    }
    return `ok ${typeof value} ${Object.prototype.toString.call(value)}`;
  } catch (error) {
    if (typeof error === "object" && error !== null) {
      return `threw ${(error as Error).name}: ${portable((error as Error).message)}`;
    }
    return `threw ${String(error)}`;
  }
};

const chain = (target: object): string[] => {
  const names: string[] = [];
  for (let at = Object.getPrototypeOf(target); at !== null; at = Object.getPrototypeOf(at)) {
    const constructor = Object.getOwnPropertyDescriptor(at, "constructor")?.value;
    names.push(typeof constructor === "function" ? constructor.name : "?");
  }
  return names;
};

const dump = (name: string): Record<string, unknown> => {
  const out = dumpValue(name, Reflect.get(globalThis, name));
  out.own = members(globalThis).filter((line) => line.startsWith(`${name}:`));
  return out;
};

const dumpValue = (name: string, value: unknown): Record<string, unknown> => {
  const out: Record<string, unknown> = {};
  if (typeof value !== "function" && (typeof value !== "object" || value === null)) return out;
  const object = value as object;
  out.statics = members(object);
  out.chain = chain(object);
  out.tag = Object.prototype.toString.call(object);
  if (typeof value !== "function") {
    return out;
  }
  const constructor = value as new (...args: unknown[]) => unknown;
  out.call0 = attempt(() => (value as () => unknown)());
  out.new0 = attempt(() => new constructor());
  out.newUndefined = attempt(() => new constructor(undefined));
  out.newNull = attempt(() => new constructor(null));
  out.newObject = attempt(() => new constructor({}));
  out.newString = attempt(() => new constructor("x"));
  const prototype = Reflect.get(value, "prototype") as object | undefined;
  if (typeof prototype === "object" && prototype !== null) {
    out.prototype = members(prototype);
    out.prototypeChain = chain(prototype);
    out.prototypeTag = Object.prototype.toString.call(prototype);
    const receivers: Array<[string, () => unknown]> = [
      ["plain", () => ({})],
      ["undefined", () => undefined],
      ["bare", () => Object.create(prototype)],
      ["self", () => prototype],
    ];
    const on: Record<string, string> = {};
    for (const key of Reflect.ownKeys(prototype)) {
      if (key === "constructor") continue;
      const descriptor = Object.getOwnPropertyDescriptor(prototype, key);
      if (descriptor === undefined) continue;
      const callable: unknown = "value" in descriptor ? descriptor.value : descriptor.get;
      if (typeof callable !== "function") continue;
      for (const [label, receiver] of receivers) {
        on[`${String(key)} on ${label}`] = attempt(() =>
          Reflect.apply(callable as (...args: unknown[]) => unknown, receiver(), []),
        );
      }
      if (descriptor.set !== undefined) {
        for (const [label, receiver] of receivers) {
          on[`${String(key)} set on ${label}`] = attempt(() =>
            Reflect.apply(descriptor.set as (...args: unknown[]) => unknown, receiver(), [1]),
          );
        }
      }
    }
    if (!NO_RECEIVERS.has(name)) out.receivers = on;
  }
  return out;
};

const names = (): string[] =>
  Object.getOwnPropertyNames(globalThis)
    .filter(
      (name) =>
        !LANGUAGE.has(name) && name !== "setTimeout" && name !== "setInterval" && name !== "self",
    )
    .sort();

const area = (pick: (name: string) => boolean) => () =>
  Object.fromEntries(
    names()
      .filter(pick)
      .map((name) => [name, dump(name)]),
  );

export const names_ = query(() => names());
export const shapeA = query(area((name) => /^[A-C]/.test(name)));
export const shapeD = query(area((name) => /^[D-E]/.test(name)));
export const shapeF = query(area((name) => /^[F-H]/.test(name)));
export const shapeI = query(area((name) => /^[I-P]/.test(name)));
export const shapeQ = query(area((name) => /^[Q-R]/.test(name)));
export const shapeS = query(area((name) => /^[S-T]/.test(name)));
export const shapeU = query(area((name) => /^[U-Z]/.test(name)));
export const shapeLower = query(area((name) => /^[a-z]/.test(name)));

export const temporalShape = query(() => {
  const namespace: unknown = Reflect.get(globalThis, "Temporal");
  if (typeof namespace !== "object" || namespace === null) return "none";
  const out: Record<string, unknown> = { namespace: dumpValue("Temporal", namespace) };
  for (const name of Object.getOwnPropertyNames(namespace).sort()) {
    out[name] = dumpValue(name, Reflect.get(namespace, name));
  }
  return out;
});
