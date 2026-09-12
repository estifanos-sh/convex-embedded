import type { StopOnUpdate } from "../runtime/runner";

export function subscribe<T>(listeners: Set<T>, listener: T): StopOnUpdate {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}
