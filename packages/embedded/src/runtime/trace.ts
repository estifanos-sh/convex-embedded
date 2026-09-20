import { errorMessage } from "../lib/error";
import { getWallTime } from "../lib/time";
import { callSafely } from "./call";

/** OpenTelemetry's attribute value set: primitives and homogeneous primitive arrays. */
export type AttributeValue =
  | string
  | number
  | boolean
  | readonly string[]
  | readonly number[]
  | readonly boolean[];

export type Attributes = Readonly<Record<string, AttributeValue | undefined>>;

/** A timed point inside a span. */
export interface SpanEvent {
  readonly name: string;
  /** Epoch milliseconds. */
  readonly at: number;
  readonly attributes?: Attributes;
}

/**
 * One unit of traced work. A span is published to listeners twice: when it opens, with no `end`,
 * and again when it closes. Times are epoch milliseconds so a span crossing a worker boundary
 * keeps its place on the page's timeline.
 */
export interface Span {
  readonly id: string;
  readonly parent?: string;
  readonly name: string;
  readonly start: number;
  readonly end?: number;
  readonly attributes: Attributes;
  readonly events: readonly SpanEvent[];
  readonly error?: string;
}

export type SpanListener = (span: Span) => void;

/** An open span's mutable side, handed to the work it measures. */
export interface Live {
  readonly id: string;
  set(attributes: Attributes): void;
  event(name: string, attributes?: Attributes): void;
}

export interface Trace {
  /** Whether anything receives spans. Producers skip expensive attribute work when false. */
  readonly listening: boolean;
  /** Runs `run` inside a span named `name`; the span closes with `run`'s outcome. */
  span<T>(
    this: void,
    name: string,
    attributes: Attributes,
    run: (live: Live) => Promise<T>,
    parent?: string,
  ): Promise<T>;
  /** Opens a span the caller closes with `close`. */
  open(this: void, name: string, attributes: Attributes, parent?: string): Live;
  close(this: void, live: Live, error?: unknown): void;
  /** Publishes a span produced elsewhere, such as one that crossed a worker boundary. */
  publish(this: void, span: Span): void;
  subscribe(this: void, listener: SpanListener): () => void;
}

class OpenSpan implements Live {
  end: number | undefined;
  error: string | undefined;
  attributes: Attributes;
  readonly events: SpanEvent[] = [];

  constructor(
    readonly id: string,
    readonly name: string,
    readonly start: number,
    attributes: Attributes,
    readonly parent: string | undefined,
    private readonly clock: () => number,
  ) {
    this.attributes = attributes;
  }

  set(attributes: Attributes): void {
    this.attributes = { ...this.attributes, ...attributes };
  }

  event(name: string, attributes?: Attributes): void {
    this.events.push(
      attributes ? { name, at: this.clock(), attributes } : { name, at: this.clock() },
    );
  }

  snapshot(): Span {
    return {
      id: this.id,
      ...(this.parent === undefined ? {} : { parent: this.parent }),
      name: this.name,
      start: this.start,
      ...(this.end === undefined ? {} : { end: this.end }),
      attributes: this.attributes,
      events: [...this.events],
      ...(this.error === undefined ? {} : { error: this.error }),
    };
  }
}

export interface TraceOptions {
  /** Receives every span ahead of the listeners; a worker forwards its spans to the page here. */
  upstream?: SpanListener;
  /** Whether the upstream currently has anyone behind it. */
  listening?: () => boolean;
}

/** @param scope Prefix for span ids, so spans from different runtimes never collide on one page. */
export function createTrace(scope: string, options: TraceOptions = {}): Trace {
  const { upstream } = options;
  const listeners = new Set<SpanListener>();
  const open = new Map<string, OpenSpan>();
  const clock = getWallTime;
  let next = 1;

  const publish = (span: Span): void => {
    if (upstream) callSafely(() => upstream(span));
    for (const listener of Array.from(listeners)) callSafely(() => listener(span));
  };

  const trace: Trace = {
    get listening() {
      return listeners.size > 0 || (upstream !== undefined && (options.listening?.() ?? true));
    },
    open(name, attributes, parent) {
      const live = new OpenSpan(`${scope}:${next}`, name, clock(), attributes, parent, clock);
      next += 1;
      open.set(live.id, live);
      publish(live.snapshot());
      return live;
    },
    close(live, error) {
      const span = open.get(live.id);
      if (!span) return;
      open.delete(live.id);
      span.end = clock();
      if (error !== undefined) span.error = errorMessage(error);
      publish(span.snapshot());
    },
    async span(name, attributes, run, parent) {
      const live = trace.open(name, attributes, parent);
      try {
        const result = await run(live);
        trace.close(live);
        return result;
      } catch (error) {
        trace.close(live, error);
        throw error;
      }
    },
    publish,
    subscribe(listener) {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
  };
  return trace;
}
