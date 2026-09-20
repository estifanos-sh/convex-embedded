import type { StopOnUpdate } from "../runtime/runner";
import { createTrace, type Trace } from "../runtime/trace";

export function subscribe<T>(listeners: Set<T>, listener: T): StopOnUpdate {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** A trace that reports each transition of whether anyone listens to it. */
export function relay(scope: string, listen: (listening: boolean) => void): Trace {
  const trace = createTrace(scope);
  return {
    get listening() {
      return trace.listening;
    },
    open: trace.open,
    close: trace.close,
    span: trace.span,
    publish: trace.publish,
    subscribe(listener) {
      const before = trace.listening;
      const stop = trace.subscribe(listener);
      if (!before && trace.listening) listen(true);
      let stopped = false;
      return () => {
        if (stopped) return;
        stopped = true;
        stop();
        if (!trace.listening) listen(false);
      };
    },
  };
}
