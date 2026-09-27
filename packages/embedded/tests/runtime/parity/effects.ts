import { afterAll, beforeAll, describe, expect, test, vi } from "vitest";

import { Parity, ids, shape, type Outcome } from "../../testkit/parity";
import { waitUntil } from "../../testkit/runtime";

let parity: Parity;

beforeAll(async () => {
  parity = await Parity.open("parity_effects");
});

afterAll(() => parity.close());

/**
 * The marks both sides leave after their scheduled work settles. `convex-test` runs jobs on fake
 * timers, so the hosted side runs first under them and the embedded side on real ones.
 */
async function marks(
  steps: Array<[name: string, args: Record<string, unknown>]>,
): Promise<[Outcome[], Outcome[]]> {
  vi.useFakeTimers();
  const hosted: Outcome[] = [];
  try {
    for (const [name, args] of steps) {
      hosted.push(await parity.one("hosted", "mutation", name, args));
      await parity.convex.finishAllScheduledFunctions(vi.runAllTimers);
    }
  } finally {
    vi.useRealTimers();
  }
  const embedded: Outcome[] = [];
  for (const [name, args] of steps)
    embedded.push(await parity.one("embedded", "mutation", name, args));
  await waitUntil(
    async () => (await parity.runner.rows.read("_scheduled_jobs", null)).rows,
    (jobs) => jobs.every((job) => job.state !== "pending" && job.state !== "running"),
    "scheduled jobs to settle",
    5_000,
  );
  hosted.push(await parity.one("hosted", "query", "marks"));
  embedded.push(await parity.one("embedded", "query", "marks"));
  return [hosted, embedded];
}

const jobIds = /^[0-9]+_scheduled_functions$|^_scheduled_functions\|[0-9a-f]{32}$/;

describe("scheduler parity", () => {
  test("runAfter and runAt order jobs by their due time, not by scheduling order", async () => {
    const now = Date.now();
    const [hosted, embedded] = await marks([
      [
        "schedule",
        {
          jobs: [
            { after: 40, label: "late" },
            { after: 0, label: "now" },
            { at: now + 20, label: "mid" },
          ],
        },
      ],
    ]);
    expect(embedded.map((o) => shape(o, jobIds))).toEqual(hosted.map((o) => shape(o, jobIds)));
    expect(embedded.at(-1)).toEqual({ ok: ["now", "mid", "late"] });
  });

  test("a job canceled in its own mutation, or later by id, never runs", async () => {
    const [hosted, embedded] = await marks([
      [
        "schedule",
        {
          jobs: [
            { after: 0, label: "canceled" },
            { after: 0, label: "kept" },
          ],
          cancel: [0],
        },
      ],
    ]);
    expect(embedded.at(-1)).toEqual(hosted.at(-1));
    expect(embedded.at(-1)).toEqual({ ok: ["now", "mid", "late", "kept"] });
  });

  test("a mutation that throws after scheduling leaves no job", async () => {
    const [hosted, embedded] = await marks([
      ["schedule", { jobs: [{ after: 0, label: "lost" }], fail: true }],
    ]);
    expect(embedded).toEqual(hosted);
    expect(embedded.at(-1)).toEqual({ ok: ["now", "mid", "late", "kept"] });
  });

  test("a scheduled job that schedules another runs the chain", async () => {
    const [hosted, embedded] = await marks([["chain", { depth: 2 }]]);
    expect(embedded.at(-1)).toEqual(hosted.at(-1));
    expect(embedded.at(-1)).toEqual({
      ok: ["now", "mid", "late", "kept", "chain-2", "chain-1", "chain-0"],
    });
  });

  test("runAfter refuses a negative or non-finite delay the way Convex does", async () => {
    for (const after of [-1, Number.NaN, Number.POSITIVE_INFINITY]) {
      const [h, e] = await parity.step("mutation", "schedule", {
        jobs: [{ after, label: "never" }],
      });
      expect(h).toMatchObject({ error: expect.stringContaining("`delayMs` must be") });
      expect(e).toEqual({ ...h, name: "ConvexEmbeddedInvalidArgumentError" });
    }
    const [, e] = await parity.step("mutation", "schedule", {
      jobs: [{ at: Number.NaN, label: "never" }],
    });
    expect("error" in e).toBe(true);
  });
});

describe("storage parity", () => {
  const missing = {
    hosted: { id: "00000000000000000000000_storage" },
    embedded: { id: `_storage|${"0".repeat(32)}` },
  };

  test("a missing file has no url and no metadata", async () => {
    const [h, e] = await parity.step("mutation", "files", missing);
    expect(e).toEqual(h);
    expect(e).toEqual({ ok: { url: "string", missingUrl: null, missingMetadata: null } });
  });

  test("deleting a missing file fails on both", async () => {
    const [h, e] = await parity.step("mutation", "fileDelete", missing);
    expect("error" in h).toBe(true);
    expect("error" in e).toBe(true);
  });

  async function stored(text: string): Promise<{ hosted: string[]; embedded: string[] }> {
    const outcomes = await parity.step("action", "fileStore", { text });
    const shapes = parity.shapes(outcomes);
    expect(shapes[1]).toEqual(shapes[0]);
    return ids([
      { ok: Reflect.get(Object(Reflect.get(Object(outcomes[0]), "ok")), "id") },
      { ok: Reflect.get(Object(Reflect.get(Object(outcomes[1]), "ok")), "id") },
    ]);
  }

  test("a stored file reads back Convex's metadata shape, with a base64 digest", async () => {
    const file = await stored("abc");
    const read = parity.shapes(
      await parity.step("query", "fileRead", {
        hosted: { id: file.hosted[0] },
        embedded: { id: file.embedded[0] },
      }),
    );
    // `convex-test` keeps no content type on a stored blob; Convex and the embedded runtime do.
    expect(read[1]).toEqual({
      ok: {
        ...Object(Reflect.get(Object(read[0]), "ok")),
        system: {
          ...Object(Reflect.get(Object(Reflect.get(Object(read[0]), "ok")), "system")),
          contentType: "text/plain",
        },
      },
    });
    expect(read[1]).toMatchObject({
      ok: {
        system: { size: 3, sha256: "ungWv48Bz+pBQUDeXa4iI7ADYaOWF3qctBD/YfIAFa0=" },
        url: "string",
      },
    });
    const metadata = shape(
      await parity.one("embedded", "query", "fileMetadata", { id: file.embedded[0] }),
      /^_storage\|/,
    );
    expect(metadata).toEqual({
      ok: {
        storageId: "#0",
        size: 3,
        contentType: "text/plain",
        sha256: "ungWv48Bz+pBQUDeXa4iI7ADYaOWF3qctBD/YfIAFa0=",
      },
    });
  });

  test("a delete inside a mutation that throws is rolled back; a committed one removes the file", async () => {
    const file = await stored("abc");
    const read = parity.shapes(
      await parity.step("query", "fileRead", {
        hosted: { id: file.hosted[0] },
        embedded: { id: file.embedded[0] },
      }),
    );
    const failed = await parity.step("mutation", "fileDelete", {
      hosted: { id: file.hosted[0], fail: true },
      embedded: { id: file.embedded[0], fail: true },
    });
    expect(failed[0]).toEqual({ error: "after delete", name: "Error" });
    expect(failed[1]).toEqual(failed[0]);
    const kept = parity.shapes(
      await parity.step("query", "fileRead", {
        hosted: { id: file.hosted[0] },
        embedded: { id: file.embedded[0] },
      }),
    );
    expect(kept[1]).toEqual(read[1]);

    const deleted = await parity.step("mutation", "fileDelete", {
      hosted: { id: file.hosted[0] },
      embedded: { id: file.embedded[0] },
    });
    expect(deleted[1]).toEqual(deleted[0]);
    const gone = parity.shapes(
      await parity.step("query", "fileRead", {
        hosted: { id: file.hosted[0] },
        embedded: { id: file.embedded[0] },
      }),
    );
    expect(gone[1]).toEqual(gone[0]);
    expect(gone[1]).toEqual({ ok: { system: null, url: "object" } });
  });
});

describe("auth parity", () => {
  const identity = {
    issuer: "https://issuer.example",
    subject: "user-1",
    tokenIdentifier: "https://issuer.example|user-1",
    name: "User One",
  };

  test("an unauthenticated call sees null in the function and in a nested query", async () => {
    for (const [kind, name] of [
      ["query", "whoami"],
      ["mutation", "whoamiMutation"],
    ] as const) {
      const [h, e] = await parity.step(kind, name, {});
      expect(e).toEqual(h);
      expect(e).toEqual({ ok: { identity: null, nested: null } });
    }
  });

  test("an identity reaches the function and its nested query unchanged", async () => {
    for (const [kind, name] of [
      ["query", "whoami"],
      ["mutation", "whoamiMutation"],
    ] as const) {
      const [h, e] = await parity.step(kind, name, {}, identity);
      expect(e).toEqual(h);
      expect(e).toEqual({ ok: { identity, nested: identity } });
    }
  });
});

describe("action parity", () => {
  test("a ConvexError from runMutation keeps its data and the mutation's writes are gone", async () => {
    const [h, e] = await parity.step("action", "act", {
      data: { code: 7 },
      before: { kind: "gone", rank: 0 },
    });
    expect(e).toEqual(h);
    expect(e).toEqual({ ok: { outcome: { data: { code: 7 } }, count: 0 } });
  });

  test("a plain error from runMutation surfaces its message", async () => {
    const [h, e] = await parity.step("action", "act", { message: "boom" });
    expect(h).toMatchObject({
      ok: { outcome: { message: expect.stringContaining("boom") }, count: 0 },
    });
    expect(e).toMatchObject({
      ok: { outcome: { message: expect.stringContaining("boom") }, count: 0 },
    });
  });
});

describe("commit timestamp parity", () => {
  test("a pending commit timestamp is read back by index, by filter, and by get before it resolves", async () => {
    const outcomes = await parity.step("mutation", "stampInsert", { kind: "s" });
    const [h, e] = parity.shapes(outcomes).map((o) => {
      const ok = Object(Reflect.get(Object(o), "ok"));
      const doc = Object(ok.doc);
      return { ...ok, doc: { ...doc, stamp: typeof doc.stamp } };
    });
    expect(e).toEqual(h);
    expect(e).toMatchObject({
      byIndex: ["#0"],
      byFilter: ["#0"],
      pendingInGet: true,
      doc: { stamp: "string" },
    });
  });
});
