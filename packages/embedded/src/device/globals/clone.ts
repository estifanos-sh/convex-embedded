import type { NativeRun } from "../engine";
import type { Globals } from "./globals";
import { intrinsic, type Intrinsic } from "./intrinsic";
import { Uncatchable } from "./uncatchable";

const getter = (target: object, name: PropertyKey): Intrinsic => intrinsic(target, name, "get");
const method = (target: object, name: PropertyKey): Intrinsic => intrinsic(target, name, "value");

/** `value`'s slot as `read` answers it, or `undefined` when `value` has no such slot. */
const slot = (read: Intrinsic, value: object): unknown => {
  try {
    return Reflect.apply(read, value, []);
  } catch {
    return undefined;
  }
};

const typed = Object.getPrototypeOf(Uint8Array.prototype);
/** Each typed array's constructor by the name its `Symbol.toStringTag` getter answers. */
const views = new Map<unknown, unknown>(
  [
    "Int8Array",
    "Uint8Array",
    "Uint8ClampedArray",
    "Int16Array",
    "Uint16Array",
    "Int32Array",
    "Uint32Array",
    "Float16Array",
    "Float32Array",
    "Float64Array",
    "BigInt64Array",
    "BigUint64Array",
  ].map((name) => [name, Reflect.get(globalThis, name)]),
);

/** What V8's serializer reads of a value, through intrinsics an application cannot replace. */
const intrinsics = {
  Array,
  ArrayBuffer,
  DataView,
  Date,
  Map,
  Set,
  RegExp,
  Error,
  errors: { EvalError, RangeError, ReferenceError, SyntaxError, TypeError, URIError },
  isError: method(Error, "isError"),
  bufferLength: getter(ArrayBuffer.prototype, "byteLength"),
  bufferDetached: getter(ArrayBuffer.prototype, "detached"),
  bufferResizable: getter(ArrayBuffer.prototype, "resizable"),
  bufferMaximum: getter(ArrayBuffer.prototype, "maxByteLength"),
  sharedLength: getter(SharedArrayBuffer.prototype, "byteLength"),
  viewBuffer: getter(typed, "buffer"),
  viewTag: getter(typed, Symbol.toStringTag),
  viewOffset: getter(typed, "byteOffset"),
  viewLength: getter(typed, "length"),
  dataBuffer: getter(DataView.prototype, "buffer"),
  dataOffset: getter(DataView.prototype, "byteOffset"),
  dataLength: getter(DataView.prototype, "byteLength"),
  regexpSource: getter(RegExp.prototype, "source"),
  regexpGlobal: getter(RegExp.prototype, "global"),
  regexpFlags: getter(RegExp.prototype, "flags"),
  mapSize: getter(Map.prototype, "size"),
  setSize: getter(Set.prototype, "size"),
  mapEach: method(Map.prototype, "forEach"),
  mapSet: method(Map.prototype, "set"),
  setEach: method(Set.prototype, "forEach"),
  setAdd: method(Set.prototype, "add"),
  dateTime: method(Date.prototype, "getTime"),
  weakMapHas: method(WeakMap.prototype, "has"),
  weakSetHas: method(WeakSet.prototype, "has"),
  functionText: method(Function.prototype, "toString"),
  objectText: method(Object.prototype, "toString"),
  primitives: [Number, String, Boolean, BigInt].map((type) => method(type.prototype, "valueOf")),
  symbolValue: method(Symbol.prototype, "valueOf"),
  copy: method(typed, "set"),
};

/** The prototype of an iterator helper (`[].values().map(f)`). */
function helper(): unknown {
  const values: object = [].values();
  const map: unknown = Reflect.get(values, "map");
  return typeof map === "function"
    ? Object.getPrototypeOf(Reflect.apply(map, values, [(x: unknown) => x]))
    : undefined;
}

/**
 * The prototypes whose objects V8's serializer refuses, which the shim tells by the tag their
 * prototype gives (a promise has no slot a script can read without effects).
 */
const refused = new Set<unknown>(
  [
    Promise.prototype,
    Object.getPrototypeOf(function* () {}).prototype,
    Object.getPrototypeOf(async function* () {}).prototype,
    Object.getPrototypeOf([][Symbol.iterator]()),
    Object.getPrototypeOf(new Map()[Symbol.iterator]()),
    Object.getPrototypeOf(new Set()[Symbol.iterator]()),
    Object.getPrototypeOf(""[Symbol.iterator]()),
    Object.getPrototypeOf(/a/[Symbol.matchAll]("")),
    helper(),
  ].filter((prototype) => prototype !== undefined),
);

/** The detached buffer's text (V8's `kDataCloneErrorDetachedArrayBuffer`). */
const DETACHED = "An ArrayBuffer is detached and could not be cloned.";

/** A data property of `value`, as V8's `GetDataProperty` finds one: an accessor answers nothing. */
const data = (value: object, key: PropertyKey): unknown => {
  for (let at: object | null = value; at !== null; at = Object.getPrototypeOf(at)) {
    const found = Object.getOwnPropertyDescriptor(at, key);
    if (found !== undefined) return "value" in found ? found.value : undefined;
  }
  return undefined;
};

/** `value` as V8's `NoSideEffectsToString` prints a value it cannot clone. */
const described = (value: unknown): string => {
  if (typeof value === "symbol") return String(value);
  if (typeof value === "function") return Reflect.apply(intrinsics.functionText, value, []);
  if (typeof value !== "object" || value === null) return String(value);
  if (data(value, "toString") === intrinsics.objectText) {
    const constructor = data(value, "constructor");
    if (typeof constructor === "function") {
      const name = Object.getOwnPropertyDescriptor(constructor, "name")?.value;
      if (typeof name === "string" && name !== "") return `#<${name}>`;
    }
  }
  const tag = data(value, Symbol.toStringTag);
  if (typeof tag === "string") return `[object ${tag}]`;
  return Array.isArray(value) ? "[object Array]" : "[object Object]";
};

/** Makes `structuredClone` refuse the objects of a class whose prototype is `prototype`. */
export function refuse(prototype: object): void {
  refused.add(prototype);
}

/** The prototype `value`'s `Symbol.toStringTag` comes from, as a refused builtin's would. */
const tagged = (value: object): unknown => {
  for (let at: object | null = value; at !== null; at = Object.getPrototypeOf(at)) {
    if (Object.getOwnPropertyDescriptor(at, Symbol.toStringTag) !== undefined) return at;
  }
  return undefined;
};

/**
 * One `structuredClone` call: V8's `ValueSerializer` and `ValueDeserializer` as one walk
 * (`crates/isolate/src/ops/structured_clone.rs` runs both). Each object is cloned once, so the
 * clone keeps the source's sharing and cycles; a typed array clones its whole buffer.
 */
class Walk {
  private readonly seen = new Map<object, unknown>();

  constructor(private readonly run: NativeRun) {}

  clone(value: unknown): unknown {
    if (typeof value === "symbol" || typeof value === "function") {
      throw new TypeError(`${described(value)} could not be cloned.`);
    }
    if (typeof value !== "object" || value === null) return value;
    if (this.seen.has(value)) return this.seen.get(value);
    if (this.run.proxy(value)) throw new TypeError(`${described(value)} could not be cloned.`);
    if (ArrayBuffer.isView(value)) return this.view(value);
    if (slot(intrinsics.bufferLength, value) !== undefined) return this.buffer(value);
    if (slot(intrinsics.sharedLength, value) !== undefined) {
      throw new Error(`${described(value)} could not be cloned.`);
    }
    if (Array.isArray(value)) return this.array(value);
    const time = slot(intrinsics.dateTime, value);
    if (typeof time === "number") return this.keep(value, new intrinsics.Date(time));
    if (value !== RegExp.prototype && slot(intrinsics.regexpGlobal, value) !== undefined) {
      const source = String(slot(intrinsics.regexpSource, value));
      return this.keep(
        value,
        new intrinsics.RegExp(source, String(slot(intrinsics.regexpFlags, value))),
      );
    }
    if (slot(intrinsics.mapSize, value) !== undefined) return this.map(value);
    if (slot(intrinsics.setSize, value) !== undefined) return this.set(value);
    if (Walk.erroneous(value) && !(value instanceof DOMException)) return this.error(value);
    for (const read of intrinsics.primitives) {
      const primitive = slot(read, value);
      if (primitive !== undefined) return this.keep(value, Object(primitive));
    }
    if (
      slot(intrinsics.symbolValue, value) !== undefined ||
      slot(intrinsics.weakMapHas, value) !== undefined ||
      slot(intrinsics.weakSetHas, value) !== undefined ||
      refused.has(tagged(value))
    ) {
      throw new TypeError(`${described(value)} could not be cloned.`);
    }
    return this.object(value);
  }

  /** Whether `value` is an error object (`Error.isError`), as V8's `JS_ERROR_TYPE`. */
  private static erroneous(value: object): boolean {
    return Reflect.apply(intrinsics.isError, intrinsics.Error, [value]) === true;
  }

  private keep<T>(source: object, clone: T): T {
    this.seen.set(source, clone);
    return clone;
  }

  private buffer(source: object): ArrayBuffer {
    if (slot(intrinsics.bufferDetached, source) === true) throw new TypeError(DETACHED);
    if (!(source instanceof intrinsics.ArrayBuffer))
      throw new TypeError(`${described(source)} could not be cloned.`);
    const length = Number(slot(intrinsics.bufferLength, source));
    const clone =
      slot(intrinsics.bufferResizable, source) === true
        ? new intrinsics.ArrayBuffer(length, {
            maxByteLength: Number(slot(intrinsics.bufferMaximum, source)),
          })
        : new intrinsics.ArrayBuffer(length);
    Reflect.apply(intrinsics.copy, new Uint8Array(clone), [new Uint8Array(source, 0, length)]);
    return this.keep(source, clone);
  }

  private view(source: ArrayBufferView): ArrayBufferView {
    const name = slot(intrinsics.viewTag, source);
    const constructor = views.get(name);
    const held = slot(
      constructor === undefined ? intrinsics.dataBuffer : intrinsics.viewBuffer,
      source,
    );
    if (typeof held !== "object" || held === null) throw new TypeError(DETACHED);
    if (slot(intrinsics.bufferDetached, held) === true) throw new TypeError(DETACHED);
    const buffer = this.clone(held);
    if (!(buffer instanceof intrinsics.ArrayBuffer))
      throw new TypeError(`${described(held)} could not be cloned.`);
    if (typeof constructor === "function") {
      const offset = Number(slot(intrinsics.viewOffset, source));
      const length = Number(slot(intrinsics.viewLength, source));
      const clone: unknown = Reflect.construct(constructor, [buffer, offset, length]);
      if (!ArrayBuffer.isView(clone))
        throw new TypeError(`${described(source)} could not be cloned.`);
      return this.keep(source, clone);
    }
    const offset = Number(slot(intrinsics.dataOffset, source));
    const length = Number(slot(intrinsics.dataLength, source));
    return this.keep(source, new intrinsics.DataView(buffer, offset, length));
  }

  private array(source: unknown[]): unknown[] {
    const clone = this.keep(source, new intrinsics.Array<unknown>(source.length));
    this.properties(source, clone);
    return clone;
  }

  private object(source: object): object {
    const clone = this.keep(source, {});
    this.properties(source, clone);
    return clone;
  }

  /** Own enumerable string-keyed properties, each read once in order; one a getter removed is skipped. */
  private properties(source: object, clone: object): void {
    for (const key of Object.keys(source)) {
      if (Object.getOwnPropertyDescriptor(source, key) === undefined) continue;
      const value = this.clone(Reflect.get(source, key));
      Reflect.defineProperty(clone, key, {
        value,
        writable: true,
        enumerable: true,
        configurable: true,
      });
    }
  }

  private map(source: object): Map<unknown, unknown> {
    const entries: unknown[] = [];
    Reflect.apply(intrinsics.mapEach, source, [
      (value: unknown, key: unknown) => entries.push(key, value),
    ]);
    const clone = this.keep(source, new intrinsics.Map<unknown, unknown>());
    for (let at = 0; at < entries.length; at += 2) {
      const key = this.clone(entries[at]);
      const value = this.clone(entries[at + 1]);
      Reflect.apply(intrinsics.mapSet, clone, [key, value]);
    }
    return clone;
  }

  private set(source: object): Set<unknown> {
    const entries: unknown[] = [];
    Reflect.apply(intrinsics.setEach, source, [(value: unknown) => entries.push(value)]);
    const clone = this.keep(source, new intrinsics.Set<unknown>());
    for (const entry of entries) Reflect.apply(intrinsics.setAdd, clone, [this.clone(entry)]);
    return clone;
  }

  /** V8's `WriteJSError` and `ReadJSError`: the name picks the prototype, then message, stack and cause. */
  private error(source: object): Error {
    const message = Object.getOwnPropertyDescriptor(source, "message");
    const cause = Object.getOwnPropertyDescriptor(source, "cause");
    const name = String(Reflect.get(source, "name"));
    const type = Object.hasOwn(intrinsics.errors, name)
      ? Reflect.get(intrinsics.errors, name)
      : intrinsics.Error;
    const text = message !== undefined && "value" in message ? String(message.value) : undefined;
    const stack: unknown = Reflect.get(source, "stack");
    const made: unknown = Reflect.construct(
      typeof type === "function" ? type : intrinsics.Error,
      text === undefined ? [] : [text],
    );
    if (!(made instanceof intrinsics.Error))
      throw new TypeError(`${described(source)} could not be cloned.`);
    const clone = this.keep(source, made);
    Reflect.defineProperty(clone, "stack", {
      value: typeof stack === "string" ? stack : undefined,
      writable: true,
      enumerable: false,
      configurable: true,
    });
    if (cause !== undefined && "value" in cause) {
      Reflect.defineProperty(clone, "cause", {
        value: this.clone(cause.value),
        writable: true,
        enumerable: false,
        configurable: true,
      });
    }
    return clone;
  }
}

/**
 * `structuredClone` (`udf-runtime/src/02_structured_clone.ts`), computed as V8's serializer and
 * deserializer compute it in Convex's op: what clones, how, and the TypeError (a
 * `SharedArrayBuffer`'s plain Error) and text for what cannot be cloned. Transfer is refused as
 * Convex refuses it, as it refuses a `Proxy`.
 */
export class Clone {
  constructor(readonly globals: Globals) {}

  install(): void {
    const run = this.globals.engine.natives.run;
    const uncatchable = new Uncatchable(run);
    // Named by its key: the bundler renames a local that shadows a global it reads.
    Object.assign(globalThis, {
      structuredClone: function (value: unknown, options?: unknown): unknown {
        if (options !== undefined) uncatchable.fail("structuredClone with transfer not supported");
        return new Walk(run).clone(value);
      },
    });
  }
}
