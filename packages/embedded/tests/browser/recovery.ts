import { loadWorkerFixture, replyToWorkerRequest } from "./harness/worker";
/**
 * Dedicated worker for the store-instance recovery harness. It exercises terminal detection of a
 * genuinely wedged WASM store against a real emnapi pthread pool, with no server and no coordinator.
 *
 * Flow (`op: "recover"`):
 * - opens a runtime, seeds rows, and installs a {@link StoreRecovery} with short deadlines;
 * - arms a lane and `terminate()`s the whole pthread pool mid-flight, wedging the instance so the
 *   progress-based watchdog fires;
 * - proves the controller marks the instance dead instead of allocating a second WASM linear memory
 *   inside the same worker while the first promise may still retain the old one.
 *
 * Transparent recovery requires page-level dedicated-worker rotation and is outside this harness.
 */
import { makeFunctionReference } from "convex/server";

import { initRuntime } from "../../src/browser/runtime";
import { StoreRecovery, type RecoveryHost } from "../../src/browser/recovery";
import { getTimerTime } from "../../src/lib/time";

const createDocument = makeFunctionReference<
  "mutation",
  { slug: string; title: string; updatedAt: number },
  { _id: string }
>("documents:write");

interface RecoverRequest {
  op: "recover";
  storageId: string;
  rows: number;
}

interface RecoverResult {
  rebuilt: boolean;
  degraded: boolean;
  ready: boolean;
  dead: boolean;
  rowsBefore: number;
  rowsAfter: number;
}

self.onmessage = (event: MessageEvent<RecoverRequest>) => {
  replyToWorkerRequest(recover(event.data));
};

async function recover(request: RecoverRequest): Promise<RecoverResult> {
  const { modules, storeSchema, wasm } = await loadWorkerFixture();
  const path = `convex-embedded-${request.storageId}.db`;
  const state = await initRuntime({
    modules,
    setupSchema: storeSchema,
    storagePath: path,
    storeSchema,
    wasm,
  });

  let degraded = false;
  const ready = false;
  let dead = false;
  const readyGate = deferred();
  const host: RecoveryHost = {
    now: () => getTimerTime(),
    emitDegraded: () => {
      degraded = true;
    },
    emitRemoteError: () => undefined,
    deadInstance: () => {
      dead = true;
      readyGate.resolve();
    },
    walWrite: () => state.store.wal.write(),
  };
  // Short deadlines keep the harness fast; checkpoint pacing is pushed out of the way.
  const recovery = new StoreRecovery(host, {
    walWritePollMs: 60_000,
    idleMs: 400,
    pollMs: 50,
  });
  state.recovery = recovery;

  try {
    for (let index = 0; index < request.rows; index += 1) {
      await state.runner.runMutation(createDocument, seedFields(index));
    }
    const rowsBefore = (await state.store.doc.count.read({ table: "documents" })) ?? 0;

    recovery.arm("pull");
    const liveness = setInterval(() => recovery.transportActive(), 100);
    state.pthreads?.terminateAll();

    try {
      await withTimeout(readyGate.promise, 15_000, "store-instance terminal detection");
    } finally {
      clearInterval(liveness);
    }
    if (dead) {
      return {
        dead,
        degraded,
        rebuilt: false,
        ready,
        rowsAfter: 0,
        rowsBefore,
      };
    }

    await state.runner.runMutation(createDocument, seedFields(request.rows));
    const rowsAfter = (await state.store.doc.count.read({ table: "documents" })) ?? 0;

    return {
      dead,
      degraded,
      rebuilt: ready,
      ready,
      rowsAfter,
      rowsBefore,
    };
  } finally {
    recovery.dispose();
    await state.store.close().catch(() => undefined);
    state.pthreads?.terminateAll();
    state.opfs.closeAll();
  }
}

function seedFields(index: number): {
  slug: string;
  title: string;
  updatedAt: number;
} {
  return {
    slug: `recover-${index}`,
    title: `recover-${index}`,
    updatedAt: index,
  };
}

function deferred(): { promise: Promise<void>; resolve: () => void } {
  let resolve!: () => void;
  const promise = new Promise<void>((res) => {
    resolve = res;
  });
  return { promise, resolve };
}

function withTimeout<T>(promise: Promise<T>, ms: number, label: string): Promise<T> {
  return Promise.race([
    promise,
    new Promise<T>((_, reject) =>
      setTimeout(() => reject(new Error(`${label} timed out after ${ms}ms`)), ms),
    ),
  ]);
}
