import { expect, test, vi } from "vitest";
import { commands } from "vitest/browser";

import { BundleIdentity } from "../../src/browser/identity";
import type { EmbeddedWorker, WorkerRequest } from "../../src/browser/protocol";
import { WorkerRunner } from "../../src/browser/proxy";
import { getTimerTime } from "../../src/lib/time";

declare const __CONVEX_EMBEDDED_HOSTED_URL__: string | null;

/** The page runner's default init timeout, in simulated milliseconds. */
const INIT_TIMEOUT_MS = 15_000;

/** A test that replicates through the configured deployment; without one it is skipped. */
const hosted = test.skipIf(!__CONVEX_EMBEDDED_HOSTED_URL__?.trim());

hosted(
  "reconnects an offline mutation, and its replay and a concurrent edit converge on every replica",
  async () => {
    const remoteUrl = hostedRemoteUrl();
    const runId = `offline-protocol-${getTimerTime()}-${Math.random().toString(36).slice(2)}`;
    const result = await browserCommands().embeddedOfflineConflictReconnect(remoteUrl, runId);
    // Both edits rewrite the title from `:local`, so it holds the merge of their character edits:
    // neither edit alone, and never the base.
    expect(result.title.startsWith(`${runId}:`)).toBe(true);
    expect([`${runId}:local`, `${runId}:authoritative`, `${runId}:offline`]).not.toContain(
      result.title,
    );
    expect(result.revisions).toBe(0);
    expect(result.offlineRemoteState).toBe("offline");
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
    expect(result.observed).toEqual({ revisions: 0, title: result.title });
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

test("a silent worker fails initialization generically at the init timeout", async () => {
  const worker: EmbeddedWorker = {
    addEventListener() {},
    close() {},
    postMessage() {},
    removeEventListener() {},
    start() {},
    terminate() {},
  };
  vi.useFakeTimers();
  try {
    const runner = new WorkerRunner(
      { bundle: new BundleIdentity("modules", "schema") },
      undefined,
      {
        navigator: { locks: { request: async (_name, _options, callback) => await callback({}) } },
      },
      () => worker,
      null,
    );
    let failure: unknown;
    const opened = runner.open().catch((error: unknown) => {
      failure = error;
    });
    await vi.advanceTimersByTimeAsync(INIT_TIMEOUT_MS - 1);
    expect(failure).toBeUndefined();
    await vi.advanceTimersByTimeAsync(1);
    await opened;
    const message = failure instanceof Error ? failure.message : String(failure);

    expect(failure).toBeInstanceOf(Error);
    expect(message).toContain(`request "init" timed out after ${INIT_TIMEOUT_MS}ms`);
    expect(message).not.toMatch(/safari|webkit|ipad|iphone/i);
  } finally {
    vi.useRealTimers();
  }
});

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
    null,
  );
  try {
    localStorage.setItem(key, "first");
    const opened = runner.open().catch(() => undefined);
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
    conflictStatuses: Array<string | undefined>;
    observed: { revisions: number; title: string };
    offlineRemoteState: string;
    offlineStatuses: Array<string | undefined>;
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
