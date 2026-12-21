import { ConvexError, type Value } from "convex/values";

import { EmbeddedError } from "../lib/error";
import { getWallTime } from "../lib/time";
import { Signal, type Source } from "../lib/signal";
import { Subscription } from "../lib/subscription";
import type { Span as CoreSpan, SpanAttribute } from "../storage/call";
import type { Emitted } from "../../../../docs/spec/sync/status.yaml";
import type { Traced } from "../../../../docs/spec/runtime/client.yaml";
import { Change, type Commit } from "./change";

/** {@link Traced} */
export type AttributeValue =
  | string
  | number
  | boolean
  | readonly string[]
  | readonly number[]
  | readonly boolean[];

export type Attributes = Readonly<Record<string, AttributeValue | undefined>>;

/** {@link Traced} */
export interface SpanEvent {
  readonly name: string;
  /** {@link Traced} */
  readonly at: number;
  readonly attributes?: Attributes;
}

/** {@link Traced} */
export interface Span {
  readonly id: string;
  readonly parent?: string;
  readonly name: string;
  readonly start: number;
  readonly end?: number;
  readonly attributes: Attributes;
  readonly events: readonly SpanEvent[];
  readonly failure?: SpanFailure;
}

/** {@link Traced} */
export interface SpanFailure {
  readonly code?: string;
  readonly refusal?: string;
  readonly message: string;
  readonly name?: string;
  readonly data?: Value;
  readonly path?: string;
}

type SpanListener = (span: Span) => void;

/** {@link Traced} */
export interface Live {
  readonly id: string;
  set(attributes: Attributes): void;
  event(name: string, attributes?: Attributes): void;
}

class OpenSpan implements Live {
  end: number | undefined;
  failure: SpanFailure | undefined;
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
      ...(this.failure === undefined ? {} : { failure: this.failure }),
    };
  }
}

/** {@link Traced} */
const UNOBSERVED: Live = Object.freeze({
  id: "",
  set: () => undefined,
  event: () => undefined,
});

interface TraceOptions {
  /** {@link Traced} */
  upstream?: SpanListener;
  /** {@link Traced} */
  observed?: () => boolean;
  /** {@link Traced} */
  observe?: (observed: boolean) => void;
}

/** {@link Traced} {@link Emitted} */
export class Trace {
  private readonly spans = new Signal<Span | undefined>(undefined);
  /** {@link Traced} */
  readonly heard = new Signal<boolean>(false);
  private readonly live = new Map<string, OpenSpan>();
  private next = 1;

  constructor(
    private readonly scope: string,
    private readonly options: TraceOptions = {},
  ) {}

  /** {@link Traced} */
  get observed(): boolean {
    const { upstream, observed } = this.options;
    return this.spans.observed || (upstream !== undefined && (observed?.() ?? true));
  }

  /** {@link Traced} */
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

  close(live: Live, failure?: SpanFailure): void {
    const span = this.live.get(live.id);
    if (!span) return;
    this.live.delete(live.id);
    span.end = getWallTime();
    span.failure = failure;
    this.publish(span.snapshot());
  }

  /** {@link Traced} */
  static failure(error: unknown): SpanFailure {
    if (error instanceof EmbeddedError)
      return {
        code: error.data.code,
        message: error.message,
        ...(error.data.refusal === undefined ? {} : { refusal: error.data.refusal }),
        ...(error.data.data === undefined ? {} : { data: error.data.data }),
      };
    if (error instanceof ConvexError) return { message: error.message, data: error.data };
    if (error instanceof Error) return { message: error.message, name: error.name };
    return { message: String(error) };
  }

  /** {@link Traced} */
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
      this.close(live, Trace.failure(error));
      throw error;
    }
  }

  /** {@link Traced} */
  moved(): void {
    this.heard.write(this.observed);
  }

  /** {@link Emitted} */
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
            ...(phase.kind === "failed" ? { failure: phase.failure } : {}),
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

  /** {@link Traced} */
  publish(span: Span): void {
    const { upstream } = this.options;
    try {
      upstream?.(span);
    } catch {}
    this.spans.write(span);
  }

  /** {@link Traced} */
  static commit(span: Span): Commit | undefined {
    if (span.name !== "store.commit" || span.end === undefined) return undefined;
    const { source, tables } = span.attributes;
    if (source !== "local" && source !== "remote") return undefined;
    const keys = Array.isArray(tables)
      ? tables.flatMap((table) => (typeof table === "string" ? [table] : []))
      : [];
    return { change: Change.wholesale(keys), source };
  }

  /** {@link Traced} */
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
