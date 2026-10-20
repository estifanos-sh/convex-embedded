// What a run reads of time and chance, as Convex fixes it: `Date.now()` frozen through a query or
// mutation at its start, `Math.random()` and `crypto.getRandomValues()` drawn from a seed per run,
// module state evaluated once and kept, `performance.now()` fixed in a query and advancing with a
// mutation's work, and `performance.timeOrigin` the time the module loaded.
import { actionGeneric, mutationGeneric, queryGeneric } from "convex/server";

import { answer } from "./lib.ts";

const loadedAt = Date.now();
const loadedRandom = Math.random();
const loadedPerformance = performance.now();

const spin = (n: number): number => {
  let x = 0;
  for (let i = 0; i < n; i += 1) x += i % 7;
  return x;
};

export const dateFrozen = queryGeneric({
  args: {},
  handler: async () => {
    const first = Date.now();
    spin(200_000);
    await null;
    return answer([
      Date.now() === first,
      new Date().getTime() === first,
      Date() === new Date(first).toString(),
      new Date(0).getTime(),
      new Date(2026, 0).getFullYear(),
      first >= loadedAt,
      Number.isInteger(first),
    ]);
  },
});

export const dateClass = queryGeneric({
  args: {},
  handler: async () => {
    class Stamp extends Date {}
    const s = new Stamp();
    return answer([
      s instanceof Date,
      s instanceof Stamp,
      s.getTime() === Date.now(),
      Date.prototype.constructor === Date,
      new Date() instanceof Date,
      typeof Date.parse,
      typeof Date.UTC,
      Date.length,
      Date.name,
    ]);
  },
});

export const randomShape = queryGeneric({
  args: {},
  handler: async () => {
    const draws = [Math.random(), Math.random(), Math.random()];
    const bytes = crypto.getRandomValues(new Uint8Array(16));
    return answer([
      draws.every((x) => x >= 0 && x < 1),
      new Set(draws).size,
      bytes.length,
      typeof crypto.randomUUID(),
      /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(
        crypto.randomUUID(),
      ),
    ]);
  },
});

export const moduleState = queryGeneric({
  args: {},
  handler: async () =>
    answer([
      loadedPerformance,
      loadedRandom >= 0 && loadedRandom < 1,
      typeof loadedAt,
      performance.timeOrigin <= loadedAt + 1,
    ]),
});

export const performanceInQuery = queryGeneric({
  args: {},
  handler: async () => {
    const first = performance.now();
    spin(2_000_000);
    await null;
    return answer([performance.now() === first, first > 0, typeof performance.timeOrigin]);
  },
});

export const performanceInMutation = mutationGeneric({
  args: {},
  handler: async () => {
    const first = performance.now();
    spin(20_000_000);
    const second = performance.now();
    return answer([second > first, second - first > 1, Date.now() === Date.now()]);
  },
});

export const performanceInAction = actionGeneric({
  args: {},
  handler: async () => {
    const first = performance.now();
    const wall = Date.now();
    await new Promise((resolve) => setTimeout(resolve, 30));
    return answer([performance.now() > first, Date.now() >= wall + 30]);
  },
});
