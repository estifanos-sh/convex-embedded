/**
 * The string a Convex op argument must be, read as `serde_v8` reads one: a string, or a `String`
 * object's value; anything else fails as Convex's ops fail, a plain `Error` naming its type as
 * `serde_v8`'s `value_to_type_str` names it.
 */
export const opString = (value: unknown): string => {
  if (typeof value === "string") return value;
  const boxed = brand(Reflect.get(String.prototype, "valueOf"), value);
  if (typeof boxed === "string") return boxed;
  throw new Error(`serde_v8 error: invalid type; expected: string, got: ${typeName(value)}`);
};

const prototypeOf = (value: object): unknown => Object.getPrototypeOf(value);

const getter = (target: unknown, key: PropertyKey): unknown =>
  typeof target === "object" && target !== null
    ? Reflect.get(Object.getOwnPropertyDescriptor(target, key) ?? {}, "get")
    : undefined;

/** `method` called on `value`, or `undefined` where its brand check throws. */
const brand = (method: unknown, value: unknown): unknown => {
  if (typeof method !== "function") return undefined;
  try {
    return Reflect.apply(method, value, []);
  } catch {
    return undefined;
  }
};

const branded = (method: unknown, value: unknown): boolean => {
  if (typeof method !== "function") return false;
  try {
    Reflect.apply(method, value, []);
    return true;
  } catch {
    return false;
  }
};

/** The typed arrays V8's `type_repr` names; any other is a `TypedArray`. */
const TYPED_ARRAYS: ReadonlySet<string> = new Set([
  "BigUint64Array",
  "BigInt64Array",
  "Float64Array",
  "Float32Array",
  "Int32Array",
  "Uint32Array",
  "Int16Array",
  "Uint16Array",
  "Int8Array",
  "Uint8ClampedArray",
  "Uint8Array",
]);

export const typeName = (value: unknown): string => {
  if (value === null) return "null";
  switch (typeof value) {
    case "undefined":
      return "undefined";
    case "number":
      return "Number";
    case "boolean":
      return "Boolean";
    case "bigint":
      return "bigint";
    case "symbol":
      return "symbol";
    case "string":
      return "string";
    default:
      break;
  }
  if (branded(getter(SharedArrayBuffer.prototype, "byteLength"), value)) return "SharedArrayBuffer";
  if (ArrayBuffer.isView(value)) {
    const typed = brand(getter(prototypeOf(Uint8Array.prototype), Symbol.toStringTag), value);
    if (typeof typed !== "string") return "DataView";
    return TYPED_ARRAYS.has(typed) ? typed : "TypedArray";
  }
  if (branded(getter(ArrayBuffer.prototype, "byteLength"), value)) return "ArrayBuffer";
  const has = (prototype: object): boolean => {
    try {
      Reflect.apply(Reflect.get(prototype, "has"), value, [undefined]);
      return true;
    } catch {
      return false;
    }
  };
  if (has(WeakSet.prototype)) return "WeakSet";
  if (has(WeakMap.prototype)) return "WeakMap";
  if (has(Set.prototype)) return "Set";
  if (has(Map.prototype)) return "Map";
  const tag = Object.prototype.toString.call(value);
  if (tag === "[object Set Iterator]") return "Set Iterator";
  if (tag === "[object Map Iterator]") return "Map Iterator";
  if (tag === "[object Promise]") return "Promise";
  if (tag === "[object GeneratorFunction]" || tag === "[object AsyncGeneratorFunction]") {
    return "Generator function";
  }
  if (tag === "[object AsyncFunction]") return "Async function";
  if (branded(getter(RegExp.prototype, "source"), value)) return "RegExp";
  if (branded(Reflect.get(Date.prototype, "getTime"), value)) return "Date";
  if (Array.isArray(value)) return "array";
  if (typeof value === "function") return "function";
  return "unknown";
};
