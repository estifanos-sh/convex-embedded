import { describe, expect, test } from "vitest";

import {
  OtelMirror,
  type OpenTelemetry,
  type OtelContext,
  type OtelSpan,
} from "../../src/runtime/otel";
import { Trace, type Span } from "../../src/runtime/trace";
import { reported } from "../testkit/runtime";

describe("trace", () => {
  test("publishes a span when it opens and again when it closes", async () => {
    const trace = new Trace("t");
    const seen: Span[] = [];
    trace.subscribe((span) => seen.push(span));
    const result = await trace.span("client.query", { function: "docs:list" }, async (live) => {
      live.set({ route: "local" });
      live.event("routed", { placement: "local" });
      return 7;
    });
    expect(result).toBe(7);
    expect(seen).toHaveLength(2);
    expect(seen[0]).toMatchObject({
      attributes: { function: "docs:list" },
      events: [],
      id: "t:1",
      name: "client.query",
    });
    expect(seen[0]?.end).toBeUndefined();
    expect(seen[1]).toMatchObject({
      attributes: { function: "docs:list", route: "local" },
      events: [{ attributes: { placement: "local" }, name: "routed" }],
      id: "t:1",
    });
    expect(seen[1]?.end).toBeGreaterThanOrEqual(seen[1]?.start ?? 0);
  });

  test("closes with the error of the work it ran and rethrows it", async () => {
    const trace = new Trace("t");
    const seen: Span[] = [];
    trace.subscribe((span) => seen.push(span));
    await expect(
      trace.span("client.mutation", {}, async () => {
        throw new Error("refused");
      }),
    ).rejects.toThrow("refused");
    expect(seen.at(-1)).toMatchObject({ error: "refused", name: "client.mutation" });
  });

  test("nests through parent ids and closes an open span once", () => {
    const trace = new Trace("t");
    const seen: Span[] = [];
    trace.subscribe((span) => seen.push(span));
    const parent = trace.open("runtime.open", {});
    const child = trace.open("remote.attach", { attempt: 1 }, parent.id);
    trace.close(child);
    trace.close(child);
    trace.close(parent);
    expect(seen.map((span) => [span.name, span.parent, span.end !== undefined])).toEqual([
      ["runtime.open", undefined, false],
      ["remote.attach", "t:1", false],
      ["remote.attach", "t:1", true],
      ["runtime.open", undefined, true],
    ]);
  });

  test("listens only while a subscriber or a observed upstream exists", () => {
    const trace = new Trace("t");
    expect(trace.observed).toBe(false);
    const stop = trace.subscribe(() => undefined);
    expect(trace.observed).toBe(true);
    stop();
    expect(trace.observed).toBe(false);

    let behind = false;
    const forwarded: Span[] = [];
    const upstream = new Trace("u", {
      upstream: (span) => forwarded.push(span),
      observed: () => behind,
    });
    expect(upstream.observed).toBe(false);
    behind = true;
    expect(upstream.observed).toBe(true);
    upstream.close(upstream.open("store.commit", { source: "local" }));
    expect(forwarded).toHaveLength(2);
  });

  test("a listener that throws is reported and does not stop the others", async () => {
    const trace = new Trace("t");
    const seen: string[] = [];
    trace.subscribe(() => {
      throw new Error("listener failed");
    });
    trace.subscribe((span) => seen.push(span.name));
    const errors = await reported(() =>
      trace.publish({ attributes: {}, events: [], id: "x:1", name: "foreign", start: 1 }),
    );
    expect(seen).toEqual(["foreign"]);
    expect(errors).toHaveLength(1);
  });
});

describe("OtelMirror", () => {
  function fakeOtel() {
    const started: Array<{ name: string; options: unknown; parent: OtelContext }> = [];
    const calls: string[] = [];
    const spans = new Map<string, OtelSpan>();
    const tracer = {
      startSpan(name: string, options: { startTime: number }, context: OtelContext) {
        const span: OtelSpan = {
          setAttributes: (attributes) => {
            calls.push(`${name}.attributes:${JSON.stringify(attributes)}`);
            return span;
          },
          addEvent: (event, attributes, at) => {
            calls.push(`${name}.event:${event}:${JSON.stringify(attributes)}@${at}`);
            return span;
          },
          setStatus: (status) => {
            calls.push(`${name}.status:${status.code}:${status.message}`);
            return span;
          },
          end: (at) => {
            calls.push(`${name}.end@${at}`);
          },
        };
        spans.set(name, span);
        started.push({ name, options, parent: context });
        return span;
      },
    };
    const otel: OpenTelemetry = {
      trace: {
        getTracer: () => tracer,
        setSpan: (_context, span) => ({ getValue: () => span }),
      },
      context: { active: () => ({ getValue: () => undefined }) },
    };
    return { calls, otel, spans, started };
  }

  test("starts one OTel span per trace span and ends it with attributes, events, and status", () => {
    const { calls, otel, started } = fakeOtel();
    const trace = new Trace("t");
    const mirror = new OtelMirror(otel);
    trace.subscribe((span) => mirror.span(span));
    const live = trace.open("client.mutation", { function: "docs:save", args: undefined });
    live.event("routed", { route: "local" });
    trace.close(live, new Error("refused"));
    expect(started).toHaveLength(1);
    expect(started[0]).toMatchObject({
      name: "client.mutation",
      options: { attributes: { function: "docs:save" } },
    });
    expect(calls).toEqual([
      'client.mutation.attributes:{"function":"docs:save"}',
      expect.stringMatching(/^client\.mutation\.event:routed:\{"route":"local"\}@\d+/),
      "client.mutation.status:2:refused",
      expect.stringMatching(/^client\.mutation\.end@\d+/),
    ]);
  });

  test("parents a child under its still-open parent's context", () => {
    const { otel, spans, started } = fakeOtel();
    const trace = new Trace("t");
    const mirror = new OtelMirror(otel);
    trace.subscribe((span) => mirror.span(span));
    const parent = trace.open("client.mutation", {});
    const child = trace.open("runner.mutation", {}, parent.id);
    trace.close(child);
    trace.close(parent);
    expect(started.map((entry) => entry.name)).toEqual(["client.mutation", "runner.mutation"]);
    expect(started[1]?.parent.getValue(Symbol())).toBe(spans.get("client.mutation"));
  });
});
