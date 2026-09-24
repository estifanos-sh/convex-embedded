import { describe, expect, test } from "vitest";

import { alerts, Spans, troubled } from "../../src/devtools/spans";
import { time } from "../../src/devtools/ui/dom";
import { Trace, type Span } from "../../src/runtime/trace";

function tick(seq: number, attributes: Span["attributes"], error?: string): Span {
  return {
    id: `remote:${seq}`,
    name: "remote.tick",
    start: seq,
    end: seq + 1,
    attributes,
    events: [],
    ...(error === undefined ? {} : { error }),
  };
}

test("formats span time as a UTC clock reading", () => {
  expect(time(65_432)).toBe("00:01:05.432");
  expect(time(undefined)).toBe("");
});

describe("the retained spans", () => {
  test("keep a span once, replacing the open copy when it closes, and stop with the panel", async () => {
    const trace = new Trace("test");
    const spans = new Spans(trace);
    let invalidations = 0;
    const stop = spans.signal.subscribe(() => invalidations++);
    try {
      const live = trace.open("client.mutation", { function: "documents:write" });
      const child = trace.open("runner.mutation", { handler_ms: 3 }, live.id);
      trace.close(child);
      expect(spans.signal.get().map((span) => span.end)).toEqual([undefined, expect.any(Number)]);
      trace.close(live, new Error("rejected"));
      await new Promise<void>((resolve) => queueMicrotask(resolve));

      const retained = spans.signal.get();
      expect(retained).toHaveLength(2);
      expect(retained[1]).toMatchObject({ name: "client.mutation", error: "rejected" });
      expect(invalidations).toBe(1);

      spans.clear();
      expect(spans.signal.get()).toEqual([]);
      expect(trace.observed).toBe(true);
      spans.close();
      expect(trace.observed).toBe(false);
      trace.close(trace.open("client.query", { function: "documents:list" }));
      expect(spans.signal.get()).toEqual([]);
    } finally {
      stop();
    }
  });
});

describe("the replication alerts read newest first", () => {
  test("an accepted push followed by a failed one is the alarm, a healthy tick after an error clears it", () => {
    const failedAfterAccepted = [
      tick(3, { "push.failed": 1 }, "rejected"),
      tick(2, { "push.accepted": 1 }),
      tick(1, {}),
    ];
    expect(alerts(failedAfterAccepted).map((alert) => alert.kind)).toEqual([
      "push-accepted-then-failed",
      "remote-error",
    ]);
    expect(alerts([tick(2, {}), ...failedAfterAccepted]).map((alert) => alert.kind)).toEqual([
      "push-accepted-then-failed",
    ]);
    expect(alerts([tick(2, { "push.accepted": 1 }), tick(1, { "push.failed": 1 })])).toEqual([]);
  });

  test("names retained revisions, a blocked pull, and rebases with their counts", () => {
    const conflict: Span = {
      ...tick(2, { "push.rebases": 2 }),
      events: [
        { name: "conflict", at: 2, attributes: { table: "documents", id: "d1", rev: "r1" } },
      ],
    };
    const found = alerts([conflict, tick(1, { "pull.diagnostics": 1 }, "blocked")]);
    expect(found.map((alert) => [alert.kind, alert.severity])).toEqual([
      ["retained-revisions", "alarm"],
      ["pull-blocked", "alarm"],
      ["push-rebasing", "warn"],
    ]);
    expect(found[2]?.title).toBe("2 push rebases");
    expect(troubled(conflict)).toBe(true);
    expect(troubled(tick(3, { "push.accepted": 1 }))).toBe(false);
  });
});
