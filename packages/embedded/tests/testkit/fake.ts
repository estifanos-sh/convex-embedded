import type { WorkerRunner } from "../../src/browser/proxy";
import type { Runner } from "../../src/runtime/runner";

/** The members of T a fake draws; the rest stay undefined and fail loudly when reached. */
export type Sketch<T> = {
  [K in keyof T]?: T[K] extends (...args: never[]) => unknown
    ? T[K]
    : T[K] extends object
      ? Sketch<T[K]>
      : T[K];
};

export const worker = (sketch: Sketch<WorkerRunner>): WorkerRunner => sketch as WorkerRunner;

export const runner = (sketch: Sketch<Runner>): Runner => sketch as Runner;
