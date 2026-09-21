import { describe, expect, test } from "vitest";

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
