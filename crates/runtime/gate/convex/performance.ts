// docs/spec/runtime/engine.yaml, Clock; docs/spec/runtime/engine.yaml, Gate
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

const entry = (value: PerformanceEntry): unknown => [
  value.name,
  value.entryType,
  value.duration,
  Object.prototype.toString.call(value),
];

export const shape = query(() => [
  ["performance", "Performance", "PerformanceEntry", "PerformanceMark", "PerformanceMeasure"].map(
    (name) => described(globalThis, name),
  ),
  [Performance, PerformanceEntry, PerformanceMark, PerformanceMeasure].map((type) => [
    type.name,
    type.length,
    Object.getOwnPropertyNames(type.prototype).sort(),
    described(type.prototype, Symbol.toStringTag),
  ]),
  Object.prototype.toString.call(performance),
  Object.getPrototypeOf(performance) === Performance.prototype,
  Object.getPrototypeOf(PerformanceMark.prototype) === PerformanceEntry.prototype,
  Object.getPrototypeOf(PerformanceMeasure.prototype) === PerformanceEntry.prototype,
  Object.getPrototypeOf(Performance.prototype) === EventTarget.prototype,
  performance instanceof EventTarget,
  Object.getOwnPropertyNames(performance),
  Object.keys(performance),
  performance.onresourcetimingbufferfull,
  typeof performance.now(),
  Object.keys(performance.toJSON()),
  performance.toJSON().timeOrigin === performance.timeOrigin,
  JSON.stringify(performance) === JSON.stringify({ timeOrigin: performance.timeOrigin }),
]);

export const fromOrigin = query(() => [
  Math.abs(performance.now() - (Date.now() - performance.timeOrigin)) < 1000,
]);

export const rewound = query(() => [
  performance.now() >= 0,
  performance.mark("rewound").startTime >= 0,
]);

export const illegalConstructors = query(() =>
  each([
    () => Reflect.construct(Performance, []),
    () => Reflect.construct(PerformanceEntry, []),
    () => Reflect.construct(PerformanceMeasure, []),
    () => Reflect.construct(PerformanceMark, []),
  ]),
);

export const marks = query(() => {
  performance.clearMarks();
  performance.clearMeasures();
  const plain = performance.mark("a");
  const detailed = performance.mark("b", { detail: { nested: [1, { two: 2 }] }, startTime: 5 });
  const typed = performance.mark("c", { detail: new Uint8Array([1, 2]) });
  const constructed = new PerformanceMark("d", { startTime: 1.25, detail: "text" });
  const sameDetail = { k: 1 };
  const cloned = performance.mark("e", { detail: sameDetail });
  return [
    entry(plain),
    plain.detail,
    plain.startTime === performance.now(),
    entry(detailed),
    detailed.startTime,
    detailed.detail,
    typed.detail instanceof Uint8Array,
    Array.from(typed.detail),
    entry(constructed),
    constructed.startTime,
    constructed.detail,
    performance.getEntries().includes(constructed),
    cloned.detail === sameDetail,
    cloned.detail,
    JSON.stringify(detailed),
    Object.keys(detailed),
    Object.getOwnPropertyNames(detailed),
    performance.getEntries().map((e) => e.name),
    performance.getEntriesByType("mark").map((e) => e.name),
    performance.getEntriesByName("a").length,
    performance.getEntriesByName("b", "measure").length,
    performance.getEntriesByType("resource").length,
  ];
});

export const markRefusals = query(() =>
  each([
    () => Reflect.apply(performance.mark, performance, []),
    () => performance.mark("neg", { startTime: -1 }),
    () => new PerformanceMark("neg", { startTime: -0.5 }),
    () => performance.mark("fn", { detail: () => 1 }),
    () => performance.mark("sym", { detail: Symbol("s") }),
    () => entry(Reflect.apply(performance.mark, performance, ["nullish", null])),
    () => Reflect.apply(performance.getEntriesByName, performance, []),
    () => Reflect.apply(performance.getEntriesByType, performance, []),
    () => Reflect.apply(performance.setResourceTimingBufferSize, performance, []),
    () => performance.setResourceTimingBufferSize(10),
    () => performance.clearResourceTimings(),
    () => entry(Reflect.apply(performance.mark, performance, [42])),
  ]),
);

export const measures = query(() => {
  performance.clearMarks();
  performance.clearMeasures();
  performance.mark("start", { startTime: 10 });
  performance.mark("end", { startTime: 25 });
  performance.mark("start", { startTime: 12 });
  const measured = [
    performance.measure("between", "start", "end"),
    performance.measure("options", { start: "start", end: "end", detail: { why: 1 } }),
    performance.measure("numbers", { start: 3, end: 9 }),
    performance.measure("startDuration", { start: 2, duration: 5 }),
    performance.measure("endDuration", { end: 20, duration: 4 }),
    performance.measure("startOnly", { start: 4, end: 4 }),
    performance.measure("toMark", undefined, "end"),
    performance.measure("emptyOptions", {}, "end"),
  ];
  return [
    measured.map((m) => [entry(m), m.startTime, m.detail]),
    JSON.stringify(measured[1]),
    performance.getEntriesByType("measure").length,
    performance.getEntries().map((e) => e.entryType),
  ];
});

export const measureRefusals = query(() => {
  performance.clearMarks();
  performance.mark("m", { startTime: 1 });
  return each([
    () => Reflect.apply(performance.measure, performance, []),
    () => performance.measure("x", "missing"),
    () => performance.measure("x", { start: "m" }, "m"),
    () => performance.measure("x", { start: 1, end: 2, duration: 3 }),
    () => performance.measure("x", { start: -1, end: 2 }),
    () => performance.measure("x", { end: "missing" }),
    () => performance.measure("x", "m", "missing"),
    () => performance.measure("x", { detail: () => 1, start: 1, end: 2 }),
  ]);
});

export const clearing = query(() => {
  performance.clearMarks();
  performance.clearMeasures();
  performance.mark("a");
  performance.mark("a");
  performance.mark("b");
  performance.mark("c");
  performance.measure("from-start", { start: 0, end: 1 });
  performance.measure("from-a", "a");
  performance.measure("from-start", { start: 0, end: 2 });
  const counts = [
    performance.getEntriesByType("mark").length,
    performance.getEntriesByType("measure").length,
  ];
  performance.clearMarks("a");
  counts.push(performance.getEntriesByType("mark").length);
  performance.clearMeasures("from-start");
  counts.push(performance.getEntriesByType("measure").length);
  performance.clearMarks("missing");
  performance.clearMarks();
  performance.clearMeasures();
  counts.push(performance.getEntries().length);
  return counts;
});

export const eventCounts = query(() => each([() => typeof performance.eventCounts]));

export const timing = query(() => each([() => typeof performance.timing]));

export const navigation = query(() => each([() => typeof performance.navigation]));

export const eventTarget = actionGeneric({
  args: {},
  handler: async () => {
    const seen: unknown[] = [];
    await new Promise<void>((resolve) => {
      performance.addEventListener(
        "test",
        (event) => {
          seen.push(event.type, event.target === performance);
          resolve();
        },
        { once: true },
      );
      performance.dispatchEvent(new Event("test"));
    });
    return answer(seen);
  },
});

export const nowInAction = actionGeneric({
  args: {},
  handler: async () => {
    const start = performance.now();
    const origin = performance.timeOrigin;
    await new Promise((resolve) => setTimeout(resolve, 10));
    const end = performance.now();
    performance.clearMarks();
    const mark = performance.mark("later");
    return answer([
      end - start >= 10,
      origin > 0,
      Date.now() >= origin,
      performance.timeOrigin === origin,
      mark.startTime >= end,
      Math.round(start * 10) / 10 === start,
      Math.round(end * 10) / 10 === end,
    ]);
  },
});

export const reassigned = query(() => {
  const original = performance;
  const descriptor = Object.getOwnPropertyDescriptor(globalThis, "performance");
  Reflect.set(globalThis, "performance", 1);
  const replaced = Reflect.get(globalThis, "performance");
  Reflect.set(globalThis, "performance", original);
  return [replaced, descriptor?.writable];
});
