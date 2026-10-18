// `WeakRef` and `FinalizationRegistry` as Convex's runtime defines them
// (`udf-runtime/src/00_weakref.ts`): a strong reference, and a registry whose cleanup never runs,
// with the spec's argument checks and Convex's texts.
import { actionGeneric } from "convex/server";

import { answer, each, query } from "./lib.ts";

const described = (target: object, name: PropertyKey): unknown => {
  const found = Object.getOwnPropertyDescriptor(target, name);
  if (found === undefined) return "absent";
  return [
    found.enumerable,
    found.configurable,
    found.writable ?? "accessor",
    typeof (found.value ?? found.get),
  ];
};

export const shape = query(() => [
  described(globalThis, "WeakRef"),
  described(globalThis, "FinalizationRegistry"),
  [WeakRef, FinalizationRegistry].map((type) => [
    type.name,
    type.length,
    Object.getOwnPropertyNames(type.prototype).sort(),
    Object.getOwnPropertyNames(type).sort(),
    described(type.prototype, Symbol.toStringTag),
    described(type.prototype, "constructor"),
  ]),
  [
    WeakRef.prototype.deref,
    FinalizationRegistry.prototype.register,
    FinalizationRegistry.prototype.unregister,
  ].map((method) => [method.name, method.length]),
  Object.keys(globalThis).filter((name) => name === "WeakRef" || name === "FinalizationRegistry"),
]);

export const references = query(() => {
  const target = { a: 1 };
  const ref = new WeakRef(target);
  const fn = () => 1;
  const symbol = Symbol("unregistered");
  return [
    ref.deref() === target,
    ref.deref() === ref.deref(),
    new WeakRef(fn).deref() === fn,
    new WeakRef(symbol).deref() === symbol,
    Object.keys(ref),
    Object.getOwnPropertyNames(ref),
    JSON.stringify(ref),
    ref instanceof WeakRef,
    Object.prototype.toString.call(ref),
    class Sub extends WeakRef<object> {}.name,
    new (class Sub extends WeakRef<object> {})(target).deref() === target,
  ];
});

export const referenceRefusals = query(() =>
  each([
    () => Reflect.construct(WeakRef, [1]),
    () => Reflect.construct(WeakRef, [null]),
    () => Reflect.construct(WeakRef, [undefined]),
    () => Reflect.construct(WeakRef, ["s"]),
    () => Reflect.construct(WeakRef, [Symbol.for("registered")]),
    () => Reflect.construct(WeakRef, []).deref(),
  ]),
);

export const registries = query(() => {
  const registry = new FinalizationRegistry<string>(() => {
    throw new Error("cleanup ran");
  });
  const target = {};
  const token = {};
  const other = {};
  const symbolToken = Symbol("token");
  return [
    registry.register(target, "held"),
    registry.register(target, "held", token),
    registry.register({}, "again", token),
    Reflect.apply(registry.register, registry, [other, undefined, symbolToken]),
    Reflect.apply(registry.register, registry, [target, "different", undefined]),
    registry.unregister(token),
    registry.unregister(token),
    registry.unregister(other),
    registry.unregister(symbolToken),
    registry.unregister(target),
    Object.keys(registry),
    Object.prototype.toString.call(registry),
    JSON.stringify(registry),
  ];
});

export const registryRefusals = query(() => {
  const registry = new FinalizationRegistry(() => {});
  const target = {};
  return each([
    () => Reflect.construct(FinalizationRegistry, [undefined]),
    () => Reflect.construct(FinalizationRegistry, [{}]),
    () => Reflect.apply(registry.register, registry, [1, "held"]),
    () => registry.register(target, target),
    () => Reflect.apply(registry.register, registry, [target, "held", 1]),
    () => Reflect.apply(registry.register, registry, [target, "held", null]),
    () => Reflect.apply(registry.register, registry, [Symbol.for("registered"), "held"]),
    () => Reflect.apply(registry.unregister, registry, [1]),
    () => Reflect.apply(registry.unregister, registry, [Symbol.for("registered")]),
    () => Reflect.apply(registry.register, registry, []),
  ]);
});

export const neverCleans = actionGeneric({
  args: {},
  handler: async () => {
    let cleaned = 0;
    const registry = new FinalizationRegistry(() => {
      cleaned += 1;
    });
    for (let i = 0; i < 1000; i += 1) registry.register({ i }, i);
    await new Promise((resolve) => setTimeout(resolve, 10));
    return answer(cleaned);
  },
});
