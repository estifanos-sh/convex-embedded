import type { Span } from "./trace";
import type { Mirrored } from "../../../../docs/spec/runtime/client.yaml";

/** {@link Mirrored} */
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

/** {@link Mirrored} */
export class OtelMirror {
  private readonly tracer: OtelTracer;
  private readonly live = new Map<string, OtelSpan>();

  constructor(private readonly otel: OpenTelemetry) {
    this.tracer = otel.trace.getTracer("convex-embedded");
  }

  span(span: Span): void {
    const { otel, live } = this;
    let mirrored = live.get(span.id);
    if (mirrored === undefined) {
      const parent = span.parent === undefined ? undefined : live.get(span.parent);
      const root = otel.context.active();
      const context = parent === undefined ? root : otel.trace.setSpan(root, parent);
      mirrored = this.tracer.startSpan(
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
    if (span.failure !== undefined) {
      if (span.failure.code !== undefined)
        mirrored.setAttributes({ "error.type": span.failure.code });
      mirrored.setStatus({ code: STATUS_ERROR, message: span.failure.message });
    }
    mirrored.end(span.end);
  }
}

function defined(attributes: Span["attributes"]): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  for (const [key, value] of Object.entries(attributes)) if (value !== undefined) out[key] = value;
  return out;
}
