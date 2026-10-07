import { loadWorkerFixture, replyToWorkerRequest } from "./harness/worker";
/**
 * Dedicated worker that exercises the log fold against OPFS. It runs inside a Worker so OPFS sync
 * access handles are available, opens the WASM store, writes enough rows to grow the engine's
 * commit log, reads the current log's size in the store's own file pool before and after
 * draining its maintenance, then closes and reopens the same storage to confirm the committed rows
 * survived the fold — with no live backend.
 */
import { makeFunctionReference } from "convex/server";

import { Pool } from "./harness/pool";

import { WasmArtifact } from "../../src/browser/artifact";
import type { Opfs } from "../../src/browser/opfs";
import { Worker } from "../../src/browser/runtime";
import { drain } from "../testkit/drain";

const createDocument = makeFunctionReference<"mutation", Record<string, never>, { _id: string }>(
  "documents:write",
);

interface WalResult {
  logBefore: number;
  logAfter: number;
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
  const state = await Worker.open({
    modules,
    storagePath,
    storeSchema: storeSchema,
    wasm,
  });
  let logBefore = 0;
  let logAfter = 0;
  let rowsBefore = 0;
  const { files } = await WasmArtifact.metadata(wasm);
  try {
    for (let index = 0; index < ROW_COUNT; index += 1) {
      await state.runner.mutation(createDocument, {});
    }
    rowsBefore = (await state.store.doc.count.read({ table: "documents" })) ?? 0;
    logBefore = logSize(state.opfs, storagePath, files);
    await drain(state.store);
    logAfter = logSize(state.opfs, storagePath, files);
  } finally {
    await state.store.close().catch(() => undefined);
    state.opfs.close();
  }

  const reopened = await Worker.open({
    modules,
    storagePath,
    storeSchema: storeSchema,
    wasm,
  });
  let rowsAfterReopen = 0;
  try {
    rowsAfterReopen = (await reopened.store.doc.count.read({ table: "documents" })) ?? 0;
  } finally {
    await reopened.store.close().catch(() => undefined);
    reopened.opfs.close();
  }

  return { rowsAfterReopen, rowsBefore, logAfter, logBefore };
}

function logSize(opfs: Opfs, storagePath: string, files: readonly string[]): number {
  const slots = files.flatMap((suffix) => opfs.file(`${storagePath}${suffix}`) ?? []);
  const log = Pool.current(slots);
  if (log === undefined) throw new Error("the store's file pool holds no commit log");
  return log.size;
}
