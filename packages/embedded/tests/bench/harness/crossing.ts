import type { NativeBinding } from "../../../src/storage/native";

export interface CrossingMethodTotals {
  readonly method: string;
  readonly calls: number;
  readonly totalMs: number;
}

export interface CrossingReport {
  readonly calls: number;
  readonly totalMs: number;
  readonly byMethod: readonly CrossingMethodTotals[];
}

export interface CrossingRecorder {
  readonly binding: NativeBinding;
  report(): CrossingReport;
  reset(): void;
}

interface MethodTotals {
  calls: number;
  totalMs: number;
}

function isThenable(value: unknown): value is PromiseLike<unknown> {
  return (
    typeof value === "object" &&
    value !== null &&
    typeof (value as PromiseLike<unknown>).then === "function"
  );
}

/**
 * `NativeBinding` is flat and every one of its members is implemented by the
 * native artifact, so one member call is exactly one FFI crossing. That is the
 * property this recorder depends on: a nested surface would let a single
 * recorded call hide several crossings, and the counts would mean nothing.
 */
export function recordCrossings(inner: NativeBinding): CrossingRecorder {
  const totals = new Map<string, MethodTotals>();
  const wrapped = new Map<string, unknown>();

  const observe = (method: string, startedAt: number): void => {
    const elapsed = performance.now() - startedAt;
    let entry = totals.get(method);
    if (!entry) {
      entry = { calls: 0, totalMs: 0 };
      totals.set(method, entry);
    }
    entry.calls += 1;
    entry.totalMs += elapsed;
  };

  const binding = new Proxy(inner, {
    get(target, property, receiver) {
      const value = Reflect.get(target, property, receiver) as unknown;
      if (typeof value !== "function" || typeof property !== "string") return value;
      const cached = wrapped.get(property);
      if (cached) return cached;
      const method = value as (...args: unknown[]) => unknown;
      const wrapper = (...args: unknown[]): unknown => {
        const startedAt = performance.now();
        let result: unknown;
        try {
          result = method.apply(target, args);
        } catch (error) {
          observe(property, startedAt);
          throw error;
        }
        if (!isThenable(result)) {
          observe(property, startedAt);
          return result;
        }
        return (result as Promise<unknown>).then(
          (value) => {
            observe(property, startedAt);
            return value;
          },
          (error: unknown) => {
            observe(property, startedAt);
            throw error;
          },
        );
      };
      wrapped.set(property, wrapper);
      return wrapper;
    },
  }) as NativeBinding;

  return {
    binding,
    report: () => {
      const byMethod = [...totals.entries()]
        .map(([method, entry]) => ({ method, calls: entry.calls, totalMs: entry.totalMs }))
        .sort((left, right) => right.totalMs - left.totalMs);
      return {
        calls: byMethod.reduce((sum, entry) => sum + entry.calls, 0),
        totalMs: byMethod.reduce((sum, entry) => sum + entry.totalMs, 0),
        byMethod,
      };
    },
    reset: () => {
      totals.clear();
    },
  };
}
