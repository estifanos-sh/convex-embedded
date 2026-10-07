import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { ConvexError } from "convex/values";
import { afterEach, beforeEach, expect, test, vi } from "vitest";

import { Budget } from "../../src/server/budget";
import { Budgeted, type Limits } from "../testkit/budget";
import { settings } from "../testkit/merge/history";

vi.setConfig({ testTimeout: 600_000 });

beforeEach(() => {
  vi.useFakeTimers();
});
afterEach(() => {
  vi.useRealTimers();
});

/**
 * A replay or hosted mutation is bounded by Convex's transaction limits
 * (https://docs.convex.dev/production/state/limits: documents scanned, data read, index ranges
 * read, documents written, data written) and by nothing else. One that would cross a limit is
 * refused `EMBEDDED_INADMISSIBLE` `limitExceeded`, naming the limit, before Convex fails it
 * untyped: a pushed replay settles that way in its push, and the push answers the same
 * settlement when it is sent again. The limits are lowered here so a drawn workload crosses each.
 */
const LIMITS: Limits = {
  documentsRead: 2_000,
  bytesRead: 6 << 20,
  databaseQueries: 1_000,
  documentsWritten: 600,
  bytesWritten: 4 << 20,
};

type Workload = {
  /** The limit the workload is drawn across. */
  readonly limit: keyof Limits;
  /** How far past the limit it reaches, as a share of it. */
  readonly share: number;
  readonly name: "fill" | "scan";
  readonly args: Record<string, unknown>;
  /** Rows of `pad` bytes the deployment holds before the replay. */
  readonly seeded: { count: number; pad: number };
};

function drawn(tc: hegel.TestCase): Workload {
  const limit = tc.draw(
    gs.sampledFrom([
      "documentsWritten",
      "bytesWritten",
      "documentsRead",
      "bytesRead",
      "databaseQueries",
    ] as const),
  );
  const share = tc.draw(gs.sampledFrom([0.1, 0.2, 1.2, 1.6] as const));
  const size = Math.ceil(LIMITS[limit] * share);
  const none = { count: 0, pad: 0 };
  switch (limit) {
    case "documentsWritten":
      return { limit, share, name: "fill", args: { count: size, pad: 0 }, seeded: none };
    case "bytesWritten":
      return {
        limit,
        share,
        name: "fill",
        args: { count: Math.ceil(size / 50_000), pad: 50_000 },
        seeded: none,
      };
    case "documentsRead":
      return { limit, share, name: "scan", args: { lookups: 0 }, seeded: { count: size, pad: 0 } };
    case "bytesRead":
      return {
        limit,
        share,
        name: "scan",
        args: { lookups: 0 },
        seeded: { count: Math.ceil(size / 50_000), pad: 50_000 },
      };
    case "databaseQueries":
      return { limit, share, name: "scan", args: { lookups: size }, seeded: { count: 8, pad: 0 } };
  }
}

const NAMES: Record<keyof Limits, string> = {
  documentsRead: "documents scanned",
  bytesRead: "bytes of data read",
  databaseQueries: "index ranges read",
  documentsWritten: "documents written",
  bytesWritten: "bytes of data written",
};

test("a replay past a Convex transaction limit settles inadmissible, naming the limit, once", async () => {
  await hegel.testAsync(async (tc) => {
    const { limit, share, name, args, seeded } = drawn(tc);
    const app = new Budgeted(LIMITS);
    const batch = Math.max(1, Math.floor(LIMITS.bytesWritten / 2 / (seeded.pad + 256)));
    await app.seed(seeded.count, seeded.pad, Math.min(batch, LIMITS.documentsWritten / 2));
    const settlement = await app.push(name, args);
    if (share < 1) expect(settlement.outcome).toBe("applied");
    else {
      expect(settlement).toMatchObject({
        outcome: "rejected",
        error: { code: "EMBEDDED_INADMISSIBLE", refusal: "limitExceeded" },
      });
      expect(settlement.error?.reason).toContain(NAMES[limit]);
      expect(settlement.error?.reason).toContain("docs.convex.dev/production/state/limits");
      expect(await app.push(name, args, true)).toEqual(settlement);
    }
  }, settings(20));
});

test("a hosted mutation past a Convex transaction limit is refused typed, naming the limit", async () => {
  await hegel.testAsync(async (tc) => {
    const count = tc.draw(gs.integers({ minValue: LIMITS.documentsWritten + 1, maxValue: 1_000 }));
    const app = new Budgeted(LIMITS);
    await expect(app.call("fill", { count, pad: 0 })).rejects.toSatisfy(
      (error: unknown) =>
        error instanceof ConvexError &&
        (error.data as { code?: unknown; refusal?: unknown; message?: unknown }).code ===
          "EMBEDDED_INADMISSIBLE" &&
        (error.data as { refusal?: unknown }).refusal === "limitExceeded" &&
        String((error.data as { message?: unknown }).message).includes(NAMES.documentsWritten),
    );
  }, settings(4));
});

/**
 * A push settles a refused replay within what the replay leaves it: settling one costs no more
 * than `Budget.RESERVE` of any limit.
 */
test("settling a refused replay spends less than the reserve the replay leaves", async () => {
  const app = new Budgeted(LIMITS);
  const { settlement, spent } = await app.measured("refuse", {});
  expect(settlement.outcome).toBe("rejected");
  for (const metric of ["documentsRead", "bytesRead", "databaseQueries"] as const)
    expect(spent[metric].used, metric).toBeLessThanOrEqual(Budget.RESERVE[metric]);
});

/** A replicated query reads as far as Convex's read limits, and past them is refused typed. */
test("a replicated query past a Convex read limit is refused typed, naming the limit", async () => {
  await hegel.testAsync(async (tc) => {
    const share = tc.draw(gs.sampledFrom([0.2, 0.5, 1.2] as const));
    const rows = Math.ceil(LIMITS.documentsRead * share);
    const app = new Budgeted(LIMITS);
    await app.seed(rows, 0, LIMITS.documentsWritten / 2);
    const counted = app.count();
    if (share < 1) expect(await counted).toBe(rows);
    else
      await expect(counted).rejects.toSatisfy(
        (error: unknown) =>
          error instanceof ConvexError &&
          (error.data as { code?: unknown }).code === "EMBEDDED_INADMISSIBLE" &&
          (error.data as { refusal?: unknown }).refusal === "limitExceeded" &&
          String((error.data as { message?: unknown }).message).includes(NAMES.documentsRead),
      );
  }, settings(6));
});

const METRICS = [
  "documentsRead",
  "bytesRead",
  "databaseQueries",
  "documentsWritten",
  "bytesWritten",
  "functionsScheduled",
  "scheduledFunctionArgsBytes",
] as const;

type Metrics = Record<(typeof METRICS)[number], { used: number; remaining: number }>;

const NAMED: Record<(typeof METRICS)[number], string> = {
  documentsRead: "documents scanned",
  bytesRead: "bytes of data read",
  databaseQueries: "index ranges read",
  documentsWritten: "documents written",
  bytesWritten: "bytes of data written",
  functionsScheduled: "functions scheduled",
  scheduledFunctionArgsBytes: "bytes of scheduled function arguments",
};

function metricsOf(tc: hegel.TestCase): Metrics {
  const metric = () => ({
    used: tc.draw(gs.integers({ minValue: 0, maxValue: 40_000 })),
    remaining: tc.draw(gs.integers({ minValue: 0, maxValue: 600 })),
  });
  return {
    documentsRead: metric(),
    bytesRead: metric(),
    databaseQueries: metric(),
    documentsWritten: metric(),
    bytesWritten: metric(),
    functionsScheduled: metric(),
    scheduledFunctionArgsBytes: metric(),
  };
}

/** A nested replay may read what the transaction has left, less the reserve, never below none. */
test("a nested replay reads what is left less the reserve, and writes are not reserved", async () => {
  await hegel.testAsync((tc) => {
    const metrics = metricsOf(tc);
    const nested = Budget.nested(metrics);
    for (const metric of ["documentsRead", "bytesRead", "databaseQueries"] as const)
      expect(nested[metric]).toBe(Math.max(0, metrics[metric].remaining - Budget.RESERVE[metric]));
    expect(nested.documentsWritten).toBeUndefined();
  }, settings(48));
});

/**
 * An untyped error raised past a Convex limit is that limit's refusal, naming it and its size; an
 * untyped error naming a Convex limit is too; anything else, a typed error above all, is not, and
 * a typed error reads no metrics.
 */
test("an error is a limit's refusal exactly when a limit is crossed or the error names one", async () => {
  await hegel.testAsync(async (tc) => {
    const metrics = metricsOf(tc);
    const crossed = tc.draw(gs.booleans()) ? tc.draw(gs.sampledFrom(METRICS)) : undefined;
    // A limit used to the last unit is not crossed: only one past it is.
    metrics[tc.draw(gs.sampledFrom(METRICS))].remaining = 0;
    if (crossed !== undefined)
      metrics[crossed].remaining = -tc.draw(gs.integers({ minValue: 1, maxValue: 9 }));
    const named = tc.draw(gs.booleans());
    let reads = 0;
    const meta = {
      getTransactionMetrics: () => {
        reads += 1;
        return Promise.resolve(metrics);
      },
    };
    const message = named
      ? "Scanned too many documents. This is a Convex limit: https://x"
      : "boom";
    const refusal = await Budget.refused(meta, new Error(message));
    if (crossed !== undefined) {
      expect(refusal).toContain(NAMED[crossed]);
      expect(refusal).toContain(String(metrics[crossed].used + metrics[crossed].remaining));
    } else if (named) expect(refusal).toContain(message);
    else expect(refusal).toBeUndefined();
    expect(
      await Budget.refused(meta, new ConvexError({ code: "EMBEDDED_REJECTED", message })),
    ).toBeUndefined();
    expect(await Budget.refused(meta, message)).toBeUndefined();
    expect(reads).toBe(1);
    const hosted = await Budget.refusedHosted(meta, new Error(message));
    if (refusal === undefined) expect(hosted).toBeUndefined();
    else
      expect(hosted?.data).toEqual({
        code: "EMBEDDED_INADMISSIBLE",
        refusal: "limitExceeded",
        message: refusal,
      });
  }, settings(48));
});

/**
 * A hosted mutation's limit is its whole transaction's: the steps after its handler (authoring the
 * groups its collaborative writes compile to and mirroring them into the rows) spend the same
 * limits, and crossing one there is refused typed as crossing one in the handler is.
 */
test("a hosted mutation whose authoring crosses a Convex limit is refused typed and writes nothing", async () => {
  await hegel.testAsync(async (tc) => {
    const count = tc.draw(gs.integers({ minValue: 40, maxValue: 80 }));
    const app = new Budgeted(LIMITS);
    for (let made = 0; made < count; made += 8)
      await app.call("notes", { count: Math.min(8, count - made) });
    await expect(app.call("write", { text: "hello" })).rejects.toSatisfy(
      (error: unknown) =>
        error instanceof ConvexError &&
        (error.data as { code?: unknown }).code === "EMBEDDED_INADMISSIBLE" &&
        (error.data as { refusal?: unknown }).refusal === "limitExceeded" &&
        String((error.data as { message?: unknown }).message).includes(
          "docs.convex.dev/production/state/limits",
        ),
    );
    expect(await app.bodies()).toEqual(Array.from({ length: count }, () => ""));
  }, settings(4));
});

/** A hosted mutation that deletes rows detaches their collaborative fields, as a replay's does. */
test("a hosted mutation that deletes rows detaches their collaborative fields", async () => {
  await hegel.testAsync(async (tc) => {
    const count = tc.draw(gs.integers({ minValue: 1, maxValue: 4 }));
    const app = new Budgeted({ ...LIMITS, databaseQueries: 4_000 });
    await app.call("notes", { count });
    await app.call("write", { text: "held" });
    const ids = await app.ids();
    expect(await app.reads(ids)).toEqual(ids.map(() => true));
    await app.call("drop", {});
    expect(await app.reads(ids)).toEqual(ids.map(() => false));
  }, settings(4));
});
