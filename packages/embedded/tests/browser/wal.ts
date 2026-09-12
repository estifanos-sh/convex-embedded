import { loadWorkerFixture, replyToWorkerRequest } from "./harness/worker";
/**
 * Dedicated worker that exercises WAL truncation against OPFS. It runs inside
 * a Worker so OPFS sync access handles are available, opens the WASM store, writes enough rows to
 * grow the write-ahead log, reads the live `-wal` size through the store's own OPFS bridge before
 * and after `store.wal.write()`, then closes and reopens the same storage to confirm the
 * committed rows survived the truncation — with no live backend.
 */
import { makeFunctionReference } from "convex/server";

import { initRuntime } from "../../src/browser/runtime";

const createDocument = makeFunctionReference<"mutation", Record<string, never>, { _id: string }>(
  "documents:write",
);

interface WalResult {
  walBefore: number;
  walAfter: number;
  rowsBefore: number;
  rowsAfterReopen: number;
}

const ROW_COUNT = 200;

self.onmessage = (event: MessageEvent<{ storageId: string }>) => {
  replyToWorkerRequest(run(event.data.storageId));
};

async function run(storageId: string): Promise<WalResult> {
  const { modules, storeSchema, wasm } = await loadWorkerFixture();
  const storagePath = `convex-embedded-${storageId}.db`;
  const state = await initRuntime({
    modules,
    setupSchema: storeSchema,
    storagePath,
    storeSchema: storeSchema,
    wasm,
  });
  let walBefore = 0;
  let walAfter = 0;
  let rowsBefore = 0;
  try {
    for (let index = 0; index < ROW_COUNT; index += 1) {
      await state.runner.runMutation(createDocument, {});
    }
    rowsBefore = (await state.store.doc.count.read({ table: "documents" })) ?? 0;
    walBefore = walSize(state.opfs, storagePath);
    await state.store.wal.write();
    walAfter = walSize(state.opfs, storagePath);
  } finally {
    await state.store.close().catch(() => undefined);
    state.opfs.closeAll();
  }

  const reopened = await initRuntime({
    modules,
    setupSchema: storeSchema,
    storagePath,
    storeSchema: storeSchema,
    wasm,
  });
  let rowsAfterReopen = 0;
  try {
    rowsAfterReopen = (await reopened.store.doc.count.read({ table: "documents" })) ?? 0;
  } finally {
    await reopened.store.close().catch(() => undefined);
    reopened.opfs.closeAll();
  }

  return { rowsAfterReopen, rowsBefore, walAfter, walBefore };
}

function walSize(
  opfs: { getFileHandle(path: string): number | null; size(handle: number): number },
  storagePath: string,
): number {
  const handle = opfs.getFileHandle(`${storagePath}-wal`);
  if (handle === null) throw new Error("store did not register an OPFS write-ahead log handle");
  return opfs.size(handle);
}
