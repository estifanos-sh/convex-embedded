import { errorMessage } from "../lib/error";
import { getWallTime } from "../lib/time";
import { Signal, type Source } from "../lib/signal";
import { Subscription } from "../lib/subscription";
import type { Span as CoreSpan, SpanAttribute } from "../storage/call";
import type { Emitted } from "../../../../docs/spec/sync/status.yaml";
import { Change, type Commit } from "./change";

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

type SpanListener = (span: Span) => void;

/** An open span's mutable side, handed to the work it measures. */
export interface Live {
  readonly id: string;
  set(attributes: Attributes): void;
  event(name: string, attributes?: Attributes): void;
}

class OpenSpan implements Live {
  end: number | undefined;
  error: string | undefined;
  readonly events: SpanEvent[] = [];

  constructor(
    readonly id: string,
    readonly name: string,
    readonly start: number,
    public attributes: Attributes,
    readonly parent: string | undefined,
  ) {}

  set(attributes: Attributes): void {
    this.attributes = { ...this.attributes, ...attributes };
  }

  event(name: string, attributes?: Attributes): void {
    this.events.push(
      attributes ? { name, at: getWallTime(), attributes } : { name, at: getWallTime() },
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

/**
 * The span work runs under while nothing receives spans: it records nothing, and a span it opens
 * is published to no one, so none is built.
 */
const UNOBSERVED: Live = Object.freeze({
  id: "",
  set: () => undefined,
  event: () => undefined,
});

interface TraceOptions {
  /** Receives every span ahead of the listeners; a worker forwards its spans to the page here. */
  upstream?: SpanListener;
  /** Whether the upstream currently has anyone behind it. */
  observed?: () => boolean;
  /** Hears each transition of whether any listener is attached. */
  observe?: (observed: boolean) => void;
}

/**
 * The spans of one runtime: the core's ({@link Emitted}), relayed, and the few of the host's own
 * life no core sees.
 *
 * @param scope Prefix for span ids, so spans from different runtimes never collide on one page.
 */
export class Trace {
  private readonly spans = new Signal<Span | undefined>(undefined);
  /** Whether anything receives spans, written each time that moves: the core is told it. */
  readonly heard = new Signal<boolean>(false);
  private readonly live = new Map<string, OpenSpan>();
  private next = 1;

  constructor(
    private readonly scope: string,
    private readonly options: TraceOptions = {},
  ) {}

  /** Whether anything receives spans. Producers skip expensive attribute work when false. */
  get observed(): boolean {
    const { upstream, observed } = this.options;
    return this.spans.observed || (upstream !== undefined && (observed?.() ?? true));
  }

  /**
   * Opens a span the caller closes with `close`. While nothing receives spans the span is
   * `UNOBSERVED`: a listener that joins later hears the spans opened from then on.
   */
  open(name: string, attributes: Attributes, parent?: string): Live {
    if (!this.observed) return UNOBSERVED;
    const live = new OpenSpan(
      `${this.scope}:${this.next}`,
      name,
      getWallTime(),
      attributes,
      parent === "" ? undefined : parent,
    );
    this.next += 1;
    this.live.set(live.id, live);
    this.publish(live.snapshot());
    return live;
  }

  close(live: Live, error?: unknown): void {
    const span = this.live.get(live.id);
    if (!span) return;
    this.live.delete(live.id);
    span.end = getWallTime();
    if (error !== undefined) span.error = errorMessage(error);
    this.publish(span.snapshot());
  }

  /** Runs `run` inside a span named `name`; the span closes with `run`'s outcome. */
  async span<T>(
    name: string,
    attributes: Attributes,
    run: (live: Live) => Promise<T>,
    parent?: string,
  ): Promise<T> {
    const live = this.open(name, attributes, parent);
    try {
      const result = await run(live);
      this.close(live);
      return result;
    } catch (error) {
      this.close(live, error);
      throw error;
    }
  }

  /** Whether anything receives spans moved: a listener, or what the upstream has behind it. */
  moved(): void {
    const observed = this.observed;
    if (observed !== this.heard.get()) this.heard.write(observed);
  }

  /** Publishes one of the core's spans ({@link Emitted}). */
  relay(span: CoreSpan): void {
    const { phase } = span;
    const ended =
      phase.kind === "open"
        ? {}
        : {
            end: phase.end,
            events: phase.events.map((event) => ({
              name: event.name,
              at: event.at,
              attributes: Trace.attributes(event.attributes),
            })),
            ...(phase.kind === "failed" ? { error: phase.error } : {}),
          };
    this.publish({
      id: `core:${span.id}`,
      ...(span.parent === undefined ? {} : { parent: `core:${span.parent}` }),
      name: span.name,
      start: span.start,
      attributes: Trace.attributes(span.attributes),
      events: [],
      ...ended,
    });
  }

  private static attributes(attributes: readonly SpanAttribute[]): Attributes {
    const out: Record<string, AttributeValue> = {};
    for (const { key, value } of attributes) out[key] = value.value;
    return out;
  }

  /** Publishes a span produced elsewhere, such as one that crossed a worker boundary. */
  publish(span: Span): void {
    const { upstream } = this.options;
    try {
      upstream?.(span);
    } catch {}
    this.spans.write(span);
  }

  /** The store commit a closed `store.commit` span describes, or `undefined`. */
  static commit(span: Span): Commit | undefined {
    if (span.name !== "store.commit" || span.end === undefined) return undefined;
    const { source, tables } = span.attributes;
    if (source !== "local" && source !== "remote") return undefined;
    const keys = Array.isArray(tables)
      ? tables.flatMap((table) => (typeof table === "string" ? [table] : []))
      : [];
    return { change: Change.wholesale(keys), source };
  }

  /** What another runtime committed, read from the `store.commit` spans it published here. */
  readonly commits: Source<Commit> = {
    subscribe: (listener) =>
      this.subscribe((span) => {
        const commit = Trace.commit(span);
        if (commit) listener(commit);
      }),
  };

  subscribe(listener: SpanListener): () => void {
    const before = this.spans.observed;
    const stop = this.spans.subscribe((span) => {
      if (span !== undefined) listener(span);
    });
    if (!before) this.options.observe?.(true);
    this.moved();
    return new Subscription(() => {
      stop();
      if (!this.spans.observed) this.options.observe?.(false);
      this.moved();
    }).stop;
  }
}
