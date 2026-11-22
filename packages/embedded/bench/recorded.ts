import type { OpenTelemetry, OtelContext, OtelSpan, OtelTracer } from "../src/client/otel";
import type { Span } from "../src/client/trace";
import type { Recorded as Rule } from "../../../docs/spec/fields/sealed.yaml";

const ROOT: OtelContext = { getValue: () => undefined };

/** A span the application's tracer exported: each call's text, as a collector receives it. */
class Exported implements OtelSpan {
  constructor(private readonly texts: string[]) {}

  setAttributes(attributes: Record<string, unknown>): this {
    this.texts.push(JSON.stringify(attributes));
    return this;
  }

  addEvent(name: string, attributes: Record<string, unknown> | undefined): this {
    this.texts.push(JSON.stringify({ name, attributes }));
    return this;
  }

  setStatus(status: { code: number; message?: string }): this {
    this.texts.push(JSON.stringify(status));
    return this;
  }

  end(): void {}
}

class Tracer implements OtelTracer {
  constructor(private readonly texts: string[]) {}

  startSpan(name: string, options: { attributes?: Record<string, unknown> }): OtelSpan {
    this.texts.push(JSON.stringify({ name, attributes: options.attributes }));
    return new Exported(this.texts);
  }
}

/**
 * {@link Rule}: every text the clients of a check record, by where it goes: each span their trace
 * publishes, which is what a shown devtools panel's activity and replication tabs receive, and each
 * call their OpenTelemetry mirror makes into an application's tracer.
 */
export class Recorded {
  readonly devtools: string[] = [];
  readonly exported: string[] = [];
  readonly otel: OpenTelemetry;

  constructor() {
    const tracer = new Tracer(this.exported);
    this.otel = {
      trace: { getTracer: () => tracer, setSpan: (context) => context },
      context: { active: () => ROOT },
    };
  }

  /** Hears every span `trace` publishes, as devtools does while its panel is shown. */
  watch(trace: { subscribe(listener: (span: Span) => void): () => void }): void {
    trace.subscribe((span) => this.devtools.push(JSON.stringify(span)));
  }

  /** How many recorded texts hold any of `secrets`, in each place a trace goes. */
  count(secrets: readonly string[]): { devtools: number; otel: number } {
    const holding = (texts: readonly string[]): number =>
      texts.filter((text) => secrets.some((secret) => text.includes(secret))).length;
    return { devtools: holding(this.devtools), otel: holding(this.exported) };
  }
}
