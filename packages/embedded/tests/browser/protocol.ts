import { expect, test } from "vitest";
import { commands } from "vitest/browser";

import { BundleIdentity } from "../../src/browser/identity";
import type { EmbeddedWorker, WorkerRequest } from "../../src/browser/protocol";
import { WorkerRunner } from "../../src/browser/proxy";
import { getTimerTime } from "../../src/lib/time";

declare const __CONVEX_EMBEDDED_HOSTED_URL__: string | null;

/** A test that replicates through the configured deployment; without one it is skipped. */
const hosted = test.skipIf(!__CONVEX_EMBEDDED_HOSTED_URL__?.trim());

hosted(
  "reconnects an offline mutation, pulls authority, and retains the conflict revision",
  async () => {
    const remoteUrl = hostedRemoteUrl();
    const runId = `offline-protocol-${getTimerTime()}-${Math.random().toString(36).slice(2)}`;
    const result = await browserCommands().embeddedOfflineConflictReconnect(remoteUrl, runId);
    console.info(
      `[embedded protocol reconnect] ${JSON.stringify({
        authorityMs: result.conflictAuthorityMs,
        connectedMs: result.conflictConnectedMs,
        idleMs: result.conflictIdleMs,
        startingMs: result.conflictStartingMs,
      })}`,
    );
    expect(result.title).toBe(`${runId}:authoritative`);
    expect(result.revisions).toBeGreaterThan(0);
    expect(result.offlineHintMs).toBeLessThan(2_000);
    expect(result.offlineRemoteState).toBe("offline");
    expect(result.onlineHintMs).toBeLessThan(2_000);
    expect(result.conflictStartingMs).toBeLessThan(2_000);
    expect(result.conflictConnectedMs).toBeGreaterThanOrEqual(result.conflictStartingMs);
    expect(result.conflictConnectedMs).toBeLessThan(5_000);
    expect(result.conflictAuthorityMs).toBeGreaterThanOrEqual(result.conflictConnectedMs);
    expect(result.conflictIdleMs).toBeGreaterThanOrEqual(result.conflictAuthorityMs);
    expect(result.offlineStatuses).toContain("offline");
    expect(result.conflictStatuses).toContain("offline");
    expect(result.conflictStatuses).toContain("connected");
    expect(result.conflictStatuses).toContain("idle");
    const offlineIndex = result.offlineStatuses.indexOf("offline");
    expect(result.offlineStatuses.slice(offlineIndex + 1)).not.toContain("connected");
    expect(result.offlineStatuses.slice(offlineIndex + 1)).not.toContain("idle");
    const conflictOffline = result.conflictStatuses.indexOf("offline");
    const conflictStarting = result.conflictStatuses.indexOf("starting", conflictOffline + 1);
    const conflictConnected = result.conflictStatuses.indexOf("connected", conflictStarting + 1);
    const conflictIdle = result.conflictStatuses.indexOf("idle", conflictConnected + 1);
    expect(conflictStarting).toBeGreaterThan(conflictOffline);
    expect(conflictConnected).toBeGreaterThan(conflictStarting);
    expect(conflictIdle).toBeGreaterThan(conflictConnected);
    expect(result.observed).toEqual({
      revisions: expect.any(Number),
      title: `${runId}:authoritative`,
    });
  },
  70_000,
);

hosted(
  "hidden and terminated owners release storage to convergent followers",
  async () => {
    const remoteUrl = hostedRemoteUrl();
    const runId = `owner-handoff-${getTimerTime()}-${Math.random().toString(36).slice(2)}`;
    const result = await browserCommands().embeddedOwnerHandoff(remoteUrl, runId);

    expect(result.ownerStopped).toBe(true);
    expect(result.followerPublished).toBe(`${runId}:follower`);
    expect(result.lateTitle).toBe(`${runId}:follower`);
    expect(result.secondPublication).toBe(`${runId}:terminated-follower`);
    expect(result.finalTitle).toBe(`${runId}:terminated-follower`);
  },
  70_000,
);

test("a silent worker fails initialization generically before 30 seconds", async () => {
  const worker: EmbeddedWorker = {
    addEventListener() {},
    close() {},
    postMessage() {},
    removeEventListener() {},
    start() {},
    terminate() {},
  };
  const runner = new WorkerRunner(
    { bundle: new BundleIdentity("modules", "schema") },
    undefined,
    { navigator: { locks: { request: async (_name, _options, callback) => await callback({}) } } },
    () => worker,
  );
  const startedAt = getTimerTime();
  let failure: unknown;
  try {
    await runner.open(undefined);
  } catch (error) {
    failure = error;
  }
  const elapsed = getTimerTime() - startedAt;
  const message = failure instanceof Error ? failure.message : String(failure);

  expect(failure).toBeInstanceOf(Error);
  expect(elapsed).toBeLessThan(30_000);
  expect(message).toContain('request "init" timed out');
  expect(message).not.toMatch(/safari|webkit|ipad|iphone/i);
}, 20_000);

test("an open reads its storage id once, so a write during open cannot split scope from path", async () => {
  const key = "convex-embedded.storageId";
  const previous = localStorage.getItem(key);
  const claimed = Promise.withResolvers<void>();
  const posted: WorkerRequest[] = [];
  const worker: EmbeddedWorker = {
    addEventListener() {},
    close() {},
    postMessage(message) {
      posted.push(message);
    },
    removeEventListener() {},
    start() {},
    terminate() {},
  };
  const runner = new WorkerRunner(
    { bundle: new BundleIdentity("modules", "schema"), initTimeoutMs: 50 },
    undefined,
    {
      navigator: {
        locks: {
          request: async (_name, _options, callback) => {
            await claimed.promise;
            return await callback({});
          },
        },
      },
    },
    () => worker,
  );
  try {
    localStorage.setItem(key, "first");
    const opened = runner.open(undefined).catch(() => undefined);
    localStorage.setItem(key, "second");
    claimed.resolve();
    await opened;
  } finally {
    if (previous === null) localStorage.removeItem(key);
    else localStorage.setItem(key, previous);
  }
  const init = posted.find((request) => request.op === "init");
  expect(init?.op === "init" && init.identity?.storageId).toBe("first");
  expect(init?.op === "init" && init.storagePath).toBe("convex-embedded-first.db");
});

function hostedRemoteUrl(): string {
  const url = __CONVEX_EMBEDDED_HOSTED_URL__?.trim();
  if (!url) throw new Error("Browser protocol tests require a hosted Convex deployment.");
  return url;
}

interface BrowserProtocolCommands {
  embeddedOfflineConflictReconnect(
    remoteUrl: string,
    runId: string,
  ): Promise<{
    conflictAuthorityMs: number;
    conflictConnectedMs: number;
    conflictIdleMs: number;
    conflictStartingMs: number;
    conflictStatuses: Array<string | undefined>;
    observed: { revisions: number; title: string };
    offlineHintMs: number;
    offlineRemoteState: string;
    offlineStatuses: Array<string | undefined>;
    onlineHintMs: number;
    revisions: number;
    title: string;
  }>;
  embeddedOwnerHandoff(
    remoteUrl: string,
    runId: string,
  ): Promise<{
    finalTitle: string;
    followerPublished: string;
    lateTitle: string;
    ownerStopped: boolean;
    secondPublication: string;
  }>;
}

function browserCommands(): BrowserProtocolCommands {
  return commands as unknown as BrowserProtocolCommands;
}
