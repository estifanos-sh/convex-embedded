import type { Span } from "./trace";

/**
 * The slice of `@opentelemetry/api` the client mirrors its trace into. Structural, so an
 * application passes the module it already depends on and this package depends on nothing.
 */
export interface OpenTelemetry {
  readonly trace: {
    getTracer(name: string): OtelTracer;
    setSpan(context: OtelContext, span: OtelSpan): OtelContext;
  };
  readonly context: {
    active(): OtelContext;
  };
}

export interface OtelContext {
  getValue(key: symbol): unknown;
}

export interface OtelTracer {
  startSpan(
    name: string,
    options: { startTime: number; attributes?: Record<string, unknown> },
    context: OtelContext,
  ): OtelSpan;
}

export interface OtelSpan {
  setAttributes(attributes: Record<string, unknown>): this;
  addEvent(name: string, attributes: Record<string, unknown> | undefined, startTime: number): this;
  setStatus(status: { code: number; message?: string }): this;
  end(endTime: number): void;
}

const STATUS_ERROR = 2;

/** A trace listener that replays each span into an OpenTelemetry tracer named `convex-embedded`. */
export function otelMirror(otel: OpenTelemetry): (span: Span) => void {
  const tracer = otel.trace.getTracer("convex-embedded");
  const live = new Map<string, OtelSpan>();
  return (span) => {
    let mirrored = live.get(span.id);
    if (mirrored === undefined) {
      const parent = span.parent === undefined ? undefined : live.get(span.parent);
      const root = otel.context.active();
      const context = parent === undefined ? root : otel.trace.setSpan(root, parent);
      mirrored = tracer.startSpan(
        span.name,
        { startTime: span.start, attributes: defined(span.attributes) },
        context,
      );
      live.set(span.id, mirrored);
    }
    if (span.end === undefined) return;
    live.delete(span.id);
    mirrored.setAttributes(defined(span.attributes));
    for (const event of span.events) {
      mirrored.addEvent(event.name, event.attributes && defined(event.attributes), event.at);
    }
    if (span.error !== undefined) mirrored.setStatus({ code: STATUS_ERROR, message: span.error });
    mirrored.end(span.end);
  };
}

function defined(attributes: Span["attributes"]): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  for (const [key, value] of Object.entries(attributes)) if (value !== undefined) out[key] = value;
  return out;
}
