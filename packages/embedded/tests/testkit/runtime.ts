import { tmpdir } from "node:os";
import { join } from "node:path";

import type { DiagnosticEvent } from "../../src/runtime/events";
import type { Runner } from "../../src/runtime/runner";
import type { RemoteTick } from "../../src/storage/types";

import { getTimerTime } from "../../src/lib/time";

let counter = 0;

export function uniqueName(prefix: string): string {
  counter += 1;
  return `${prefix}_${getTimerTime()}_${counter}`;
}

export function temporaryPath(prefix = "embedded-test"): string {
  return join(tmpdir(), `${uniqueName(prefix)}.sqlite`);
}

export function createEventRunner(): { runner: Runner; emit: (event: DiagnosticEvent) => void } {
  let listener: ((event: DiagnosticEvent) => void) | undefined;
  const runner = {
    identity: { read: async () => undefined, write: async () => undefined },
    remote: { identity: { read: async () => undefined } },
    subscribeEvents: (callback: (event: DiagnosticEvent) => void) => {
      listener = callback;
      return () => undefined;
    },
  } as unknown as Runner;
  return { runner, emit: (event) => listener?.(event) };
}

export function emptyRemoteTick(): RemoteTick {
  return {
    changedResults: [],
    changedTables: [],
    pullAttempted: 0,
    pullChangesApplied: 0,
    pullDiagnostics: 0,
    pullSnapshots: 0,
    pushAccepted: 0,
    pushAttempted: 0,
    pushConflicts: 0,
    pushFailed: 0,
    pushRebases: 0,
    pushed: 0,
    received: 0,
    reconnected: false,
    retainedRevisions: [],
    settlements: [],
    rowsApplied: 0,
    sent: 0,
    storeJobs: 0,
    storeWaitMs: 0,
    turnMs: 0,
    pushHostedMsMax: 0,
    receiveMs: 0,
    settleMs: 0,
    dispatchMs: 0,
    planMs: 0,
    pageWriteMs: 0,
    hostedWaitMs: 0,
  };
}

export async function nextUpdate<T>(updates: T[], seen: number): Promise<T> {
  const started = getTimerTime();
  while (updates.length <= seen) {
    if (getTimerTime() - started > 1_000) {
      throw new Error(`timed out waiting for update ${seen + 1}`);
    }
    await new Promise((resolve) => setTimeout(resolve, 5));
  }
  return updates[seen] as T;
}

export async function waitUntil<T>(
  read: () => Promise<T>,
  accept: (value: T) => boolean,
  label: string,
  timeoutMs = 20_000,
): Promise<T> {
  const deadline = getTimerTime() + timeoutMs;
  let value = await read();
  while (!accept(value) && getTimerTime() < deadline) {
    await new Promise((resolve) => setTimeout(resolve, 100));
    value = await read();
  }
  if (!accept(value)) throw new Error(`Timed out waiting for ${label}.`);
  return value;
}
