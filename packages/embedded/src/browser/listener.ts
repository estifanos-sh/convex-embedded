import { Change } from "../runtime/change";
import type { Runner, StopOnUpdate } from "../runtime/runner";
import { createTrace, type Span, type Trace } from "../runtime/trace";

export function subscribe<T>(listeners: Set<T>, listener: T): StopOnUpdate {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** A trace that reports each transition of whether anyone listens to it. */
export function relay(scope: string, observe: (observed: boolean) => void): Trace {
  const trace = createTrace(scope);
  return {
    get observed() {
      return trace.observed;
    },
    open: trace.open,
    close: trace.close,
    span: trace.span,
    publish: trace.publish,
    subscribe(listener) {
      const before = trace.observed;
      const stop = trace.subscribe(listener);
      if (!before && trace.observed) observe(true);
      let stopped = false;
      return () => {
        if (stopped) return;
        stopped = true;
        stop();
        if (!trace.observed) observe(false);
      };
    },
  };
}

export function localCommit(span: Span): boolean {
  return (
    span.name === "store.commit" && span.end !== undefined && span.attributes.source === "local"
  );
}

// The page learns what the worker committed from its closed `store.commit` spans.
function committed(span: Span): { change: Change; source: "local" | "remote" } | undefined {
  if (span.name !== "store.commit" || span.end === undefined) return undefined;
  const { source, tables } = span.attributes;
  if (source !== "local" && source !== "remote") return undefined;
  const keys = Array.isArray(tables)
    ? tables.flatMap((table) => (typeof table === "string" ? [table] : []))
    : [];
  return { change: Change.wholesale(keys), source };
}

export function changes(trace: Trace): Runner["changes"] {
  return {
    subscribe: (listener) =>
      trace.subscribe((span) => {
        const commit = committed(span);
        if (commit) listener(commit.change, commit.source);
      }),
  };
}
