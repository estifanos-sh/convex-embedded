import { describe, expect, test } from "vitest";
import { commands, type BrowserCommands } from "vitest/browser";

import { getTimerTime } from "../../src/lib/time";
import { runWorker } from "../testkit/browser/worker";

/** The device-only coordination faults: every one runs against the packaged worker, no deployment. */
describe("browser coordination under fault", () => {
  test("two tabs opening at once elect one leader and the follower's writes reach it", async () => {
    const result = await coordination().embeddedSimultaneousOpen(channel("simultaneous"));
    expect(result.failures).toEqual([]);
    expect(result.leaders).toBe(1);
    for (const held of result.held) expect(held).toHaveLength(1);
    expect(result.pending).toEqual([1, 1]);
  }, 45_000);

  test("a leader closed mid-mutation leaves each follower write applied exactly once", async () => {
    const result = await coordination().embeddedLeaderClosedMidMutation(channel("mid-mutation"));
    expect(result.settled).toBe(result.burst);
    expect(result.rejected).toEqual([]);
    expect(result.counts).toHaveLength(result.burst);
    for (const [, count] of result.counts) expect(count).toBe(1);
    expect(result.pending).toBe(0);
  }, 90_000);

  test("a leader cached by the browser hands over and returns as a follower", async () => {
    const result = await coordination().embeddedLeaderCached(channel("bfcache"));
    expect(result.failures).toEqual([]);
    expect(result.handover).toEqual({ held: 1, pending: 0 });
    expect(result.suspended).toContain("suspended");
    expect(result.local).toBe("ready");
    expect(result.restored).toEqual({ held: 1, leads: false, pending: 1 });
  }, 45_000);

  test("a worker crash during setup fails the open and the store reopens", async () => {
    const result = await coordination().embeddedWorkerCrashDuringSetup(channel("crash"));
    expect(result.crash.milestones).toBeGreaterThanOrEqual(3);
    expect(result.crash.openError).toContain("embedded worker crashed during setup");
    expect(result.crash.openMs).toBeLessThan(10_000);
    expect(result.crash.connection.local.status).toBe("failed");
    expect(result.crash.queryError).toBeDefined();
    expect(result.reopened.leads).toBe(true);
  }, 45_000);

  test("a third tab with another remote configuration is refused with the pinned message", async () => {
    const result = await coordination().embeddedRemoteConfigMismatch(channel("remote-mismatch"));
    expect(result.refused?.error).toContain(
      "cannot attach to an existing browser runtime with a different remote configuration",
    );
    expect(result.refused?.local.status).toBe("failed");
    expect(result.failures).toEqual([]);
  }, 45_000);

  test("a follower closing during the handover leaves the survivor leading alone", async () => {
    const result = await coordination().embeddedFollowerClosedDuringHandover(channel("handover"));
    expect(result.failures).toEqual([]);
    expect(result.closedMs).toBeLessThan(5_000);
    expect(result.held).toBe(1);
    expect(result.pending).toBe(0);
  }, 60_000);

  test("reloading during runtime.open reopens the same store as owner", async () => {
    const result = await coordination().embeddedReloadDuringOpen(channel("reload"));
    expect(result.failures).toEqual([]);
    expect(result.leads).toBe(true);
    expect(result.pending).toBe(0);
    for (const ms of result.openMs) expect(ms).toBeLessThan(15_000);
  }, 90_000);

  test("a follower whose leader's worker is killed under its page still reaches a leader", async () => {
    const result = await coordination().embeddedLeaderWorkerKilled(channel("killed"));
    expect(result.outcome.ok).toBe(true);
    expect(result.held).toBe(1);
    expect(result.elapsedMs).toBeLessThan(45_000);
  }, 90_000);

  test("a worker denied OPFS opens the temporary store and reports it", async () => {
    const worker = new Worker(new URL("./boot.ts", import.meta.url), { type: "module" });
    try {
      const result = await runWorker<{
        degradations: Array<Record<string, unknown> | undefined>;
        persistence: string | undefined;
        rows: number;
      }>(
        worker,
        { op: "temporary", rows: 3, storageId: channel("temporary") },
        20_000,
        "temporary store open timed out",
        "temporary store worker failed",
      );
      expect(result.persistence).toBe("temporary");
      expect(result.degradations).toContainEqual(
        expect.objectContaining({ kind: "temporary-storage" }),
      );
      expect(result.rows).toBe(3);
    } finally {
      worker.terminate();
    }
  }, 30_000);

  // BUG: the OPFS VFS answers a refused write with -1 and turso's checkpoint swallows it: the
  // WAL write resolves, and every later statement fails with "Database schema changed". The
  // store is poisoned by one quota error. `fails` holds the lane until crates/storage fixes it.
  test.fails("a quota error during a WAL write fails that write and the store keeps taking rows", async () => {
    const worker = new Worker(new URL("./boot.ts", import.meta.url), { type: "module" });
    try {
      const result = await runWorker<{
        refusedWrites: number;
        rowsAfter: number;
        walError: string | undefined;
      }>(
        worker,
        { op: "quota", rows: 40, storageId: channel("quota") },
        30_000,
        "quota WAL write timed out",
        "quota worker failed",
      );
      expect(result.refusedWrites).toBeGreaterThan(0);
      expect(result.walError).toBeDefined();
      expect(result.rowsAfter).toBe(41);
    } finally {
      worker.terminate();
    }
  }, 45_000);
});

function channel(label: string): string {
  return `${label}-${getTimerTime()}-${Math.random().toString(36).slice(2)}`;
}

interface LockView {
  held: string[][];
  leaders: number;
  pending: number[];
  failures: string[];
}

declare module "vitest/browser" {
  interface BrowserCommands {
    embeddedSimultaneousOpen(channel: string): Promise<LockView>;
    embeddedLeaderClosedMidMutation(channel: string): Promise<{
      burst: number;
      counts: Array<[string, number]>;
      pending: number;
      rejected: string[];
      settled: number;
    }>;
    embeddedLeaderCached(channel: string): Promise<{
      failures: string[];
      handover: { held: number; pending: number };
      local: string;
      restored: { held: number; leads: boolean; pending: number };
      suspended: string | undefined;
    }>;
    embeddedWorkerCrashDuringSetup(channel: string): Promise<{
      crash: {
        connection: { local: { status: string } };
        milestones: number;
        openError: string | undefined;
        openMs: number;
        queryError: string | undefined;
      };
      reopened: { leads: boolean };
    }>;
    embeddedRemoteConfigMismatch(channel: string): Promise<{
      failures: string[];
      refused: { error: string; local: { status: string } } | undefined;
    }>;
    embeddedFollowerClosedDuringHandover(channel: string): Promise<{
      closedMs: number;
      failures: string[];
      held: number;
      pending: number;
    }>;
    embeddedReloadDuringOpen(channel: string): Promise<{
      failures: string[];
      leads: boolean;
      openMs: number[];
      pending: number;
    }>;
    embeddedLeaderWorkerKilled(channel: string): Promise<{
      elapsedMs: number;
      held: number;
      leads: boolean;
      outcome: { error?: string; ms: number; ok: boolean };
    }>;
  }
}

function coordination(): BrowserCommands {
  return commands;
}
