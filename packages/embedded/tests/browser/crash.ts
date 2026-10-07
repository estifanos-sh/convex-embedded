import { loadWorkerFixture, replyToWorkerRequest } from "./harness/worker";
/**
 * Dedicated worker for the OPFS crash certification. In `write` mode it commits documents forever,
 * posting an acknowledgement only after the WAL fence makes each one durable; the page terminates
 * it at an arbitrary moment. In `verify` mode it reopens the same storage, reports how many
 * documents survived, then proves the store still accepts, fences, and reopens a later write.
 */
import { makeFunctionReference } from "convex/server";

import { Worker } from "../../src/browser/runtime";
import { drain } from "../testkit/drain";

const createDocument = makeFunctionReference<"mutation", Record<string, never>, { _id: string }>(
  "documents:write",
);

interface CrashRequest {
  storageId: string;
  mode: "write" | "verify";
}

interface CrashVerdict {
  rows: number;
  rowsAfterWrite: number;
}

self.onmessage = (event: MessageEvent<CrashRequest>) => {
  if (event.data.mode === "write") {
    void write(event.data.storageId);
    return;
  }
  replyToWorkerRequest(verify(event.data.storageId));
};

async function open(storageId: string) {
  const { modules, storeSchema, wasm } = await loadWorkerFixture();
  return await Worker.open({
    modules,
    storagePath: `convex-embedded-${storageId}.db`,
    storeSchema,
    wasm,
  });
}

async function write(storageId: string): Promise<void> {
  const state = await open(storageId);
  for (let acknowledged = 1; ; acknowledged += 1) {
    await state.runner.mutation(createDocument, {});
    await state.store.wal.fence.write();
    if (acknowledged % 7 === 0) await drain(state.store);
    self.postMessage({ acknowledged });
  }
}

async function verify(storageId: string): Promise<CrashVerdict> {
  const first = await open(storageId);
  let rows = 0;
  try {
    rows = (await first.store.doc.count.read({ table: "documents" })) ?? 0;
    await first.runner.mutation(createDocument, {});
    await first.store.wal.fence.write();
  } finally {
    await first.store.close().catch(() => undefined);
    first.opfs.close();
  }
  const second = await open(storageId);
  try {
    const rowsAfterWrite = (await second.store.doc.count.read({ table: "documents" })) ?? 0;
    return { rows, rowsAfterWrite };
  } finally {
    await second.store.close().catch(() => undefined);
    second.opfs.close();
  }
}
