import type { OpenTelemetry } from "@estifanos-sh/convex-embedded/browser";

type Value = string | number | boolean | string[];
type Attribute = { key: string; value: Value };
type Event = { name: string; offset: number; attributes: Attribute[] };
type Finished = {
  name: string;
  start: number;
  end: number;
  error?: string;
  attributes: Attribute[];
  events: Event[];
};

/** Where a batch comes from, as the deployment's `telemetry` table records it. */
export interface Origin {
  platform: string;
  device: string;
  build: string;
  deployment: string;
}

const CONTEXT = { getValue: () => undefined };
const ERROR = 2;
const BATCH = 64;

function decodeValue(value: unknown): Value | undefined {
  if (typeof value === "string" || typeof value === "number" || typeof value === "boolean")
    return value;
  if (Array.isArray(value) && value.every((each) => typeof each === "string")) return value;
  return undefined;
}

function decodeAttributes(values: Record<string, unknown> | undefined): Attribute[] {
  return Object.entries(values ?? {}).flatMap(([key, value]) => {
    const decoded = decodeValue(value);
    return decoded === undefined ? [] : [{ key, value: decoded }];
  });
}

/**
 * The client's `otel` tracer for the demo: each finished span is kept and posted in batches to the
 * deployment's `<site>/telemetry` with the app's own `fetch`, never through the embedded client,
 * so what it sends never moves what it measures. A batch leaves when a replication turn ends, when
 * it holds 64 spans, or when the host calls `flush` (the page hides, the app backgrounds); one
 * request is in flight at a time, and what finishes meanwhile leaves when it answers.
 */
export class Telemetry implements OpenTelemetry {
  private kept: Finished[] = [];
  private state: { kind: "idle" } | { kind: "posted"; request: Promise<void> } = { kind: "idle" };

  constructor(
    private readonly site: string,
    private readonly origin: Origin,
  ) {}

  readonly context = { active: () => CONTEXT };

  readonly trace = {
    getTracer: () => ({
      startSpan: (
        name: string,
        options: { startTime: number; attributes?: Record<string, unknown> },
      ) => {
        const attributes = new Map<string, Value>();
        const events: Event[] = [];
        let error: string | undefined;
        const set = (values: Record<string, unknown> | undefined) => {
          for (const { key, value } of decodeAttributes(values)) attributes.set(key, value);
        };
        set(options.attributes);
        const span = {
          setAttributes: (values: Record<string, unknown>) => {
            set(values);
            return span;
          },
          addEvent: (event: string, values: Record<string, unknown> | undefined, time: number) => {
            events.push({
              name: event,
              offset: time - options.startTime,
              attributes: decodeAttributes(values),
            });
            return span;
          },
          setStatus: (status: { code: number; message?: string }) => {
            if (status.code === ERROR) error = status.message ?? "error";
            return span;
          },
          end: (end: number) =>
            this.finish(
              {
                name,
                start: options.startTime,
                end,
                ...(error === undefined ? {} : { error }),
                attributes: [...attributes].map(([key, value]) => ({ key, value })),
                events,
              },
              name === "remote.tick",
            ),
        };
        return span;
      },
    }),
    setSpan: () => CONTEXT,
  };

  /** Posts what is kept now. */
  flush(): void {
    if (this.state.kind === "posted" || this.kept.length === 0) return;
    const spans = this.kept;
    this.kept = [];
    const request = fetch(`${this.site}/telemetry`, {
      method: "POST",
      headers: { "Content-Type": "text/plain" },
      body: JSON.stringify({ ...this.origin, spans }),
      keepalive: true,
    }).then(
      () => this.answered(),
      () => this.answered(),
    );
    this.state = { kind: "posted", request };
  }

  private finish(span: Finished, turn: boolean): void {
    this.kept.push(span);
    if (turn || this.kept.length >= BATCH) this.flush();
  }

  private answered(): void {
    this.state = { kind: "idle" };
    if (this.kept.length >= BATCH) this.flush();
  }
}
