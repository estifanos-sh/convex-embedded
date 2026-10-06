import { loadWorkerFixture, replyToWorkerRequest } from "./harness/worker";
/**
 * Dedicated worker for the store-instance recovery harness, against its real thread workers, with
 * no server and no coordinator: elapsed time never ends a store instance, and an event does.
 *
 * Flow (`op: "recover"`):
 * - opens a runtime, seeds rows, and installs a {@link Recovery} with a short idle interval;
 * - arms a lane and closes the whole pthread pool mid-flight, silently: no event says so, and the
 *   instance is waited for across many idle intervals, never ended;
 * - raises a WASM trap on the worker global, the event a panicking store raises, and proves the
 *   controller marks the instance dead instead of allocating a second WASM linear memory inside
 *   the same worker while the first promise may still retain the old one.
 */
import { makeFunctionReference } from "convex/server";

import { Worker } from "../../src/browser/runtime";
import { Recovery } from "../../src/browser/recovery";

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
  /** Whether the instance was ended while it was only silent, before any event. */
  endedSilent: boolean;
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
  let degraded = false;
  const ready = false;
  let dead = false;
  const readyGate = deferred();
  const state = await Worker.open({
    modules,
    page: {
      frame: (frame) => {
        if (frame.local?.status === "failed") degraded = true;
      },
      observed: () => false,
      span: () => undefined,
    },
    storagePath: path,
    storeSchema,
    wasm,
  });

  // A short idle interval keeps the harness fast.
  const recovery = new Recovery(
    state,
    () => {
      dead = true;
      readyGate.resolve();
    },
    { idleMs: 400, pollMs: 50 },
  );
  state.recovery = recovery;

  try {
    for (let index = 0; index < request.rows; index += 1) {
      await state.runner.mutation(createDocument, seedFields(index));
    }
    const rowsBefore = (await state.store.doc.count.read({ table: "documents" })) ?? 0;

    recovery.arm("pull");
    const liveness = setInterval(() => recovery.active(), 100);
    state.wasm?.pthreads.close();
    await new Promise((resolve) => setTimeout(resolve, 2_000));
    const endedSilent = dead;
    self.dispatchEvent(new ErrorEvent("error", { message: "RuntimeError: unreachable executed" }));

    try {
      await withTimeout(readyGate.promise, 15_000, "store-instance terminal detection");
    } finally {
      clearInterval(liveness);
    }
    if (dead) {
      return {
        endedSilent,
        dead,
        degraded,
        rebuilt: false,
        ready,
        rowsAfter: 0,
        rowsBefore,
      };
    }

    await state.runner.mutation(createDocument, seedFields(request.rows));
    const rowsAfter = (await state.store.doc.count.read({ table: "documents" })) ?? 0;

    return {
      endedSilent,
      dead,
      degraded,
      rebuilt: ready,
      ready,
      rowsAfter,
      rowsBefore,
    };
  } finally {
    recovery.close();
    await state.store.close().catch(() => undefined);
    state.wasm?.pthreads.close();
    state.opfs.close();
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
