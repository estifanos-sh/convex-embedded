import { Change, type Commit } from "../runtime/change";
import type { Runner } from "../runtime/runner";
import type { Span, Trace } from "../runtime/trace";

export function localCommit(span: Span): boolean {
  return (
    span.name === "store.commit" && span.end !== undefined && span.attributes.source === "local"
  );
}

// The page learns what the worker committed from its closed `store.commit` spans.
function committed(span: Span): Commit | undefined {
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
        if (commit) listener(commit);
      }),
  };
}
