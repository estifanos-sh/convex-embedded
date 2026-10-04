import { loadWorkerFixture, replyToWorkerRequest } from "./harness/worker";
/**
 * Dedicated worker for the browser trap law: the `--testkit` module, made to panic inside one
 * store job. A panic aborts the module, so the call traps; it must settle `EMBEDDED_INVARIANT`,
 * every later call `EMBEDDED_STORE_ENDED`, and the same path reopen in a fresh instance onto what
 * was durable before.
 */
import { makeFunctionReference } from "convex/server";

import { WasmInstance } from "../../src/browser/instance";
import { Worker } from "../../src/browser/runtime";
import { EmbeddedError } from "../../src/lib/error";
import { record } from "../../src/lib/record";
import { testkitWasm } from "./harness/testkit";

const createDocument = makeFunctionReference<"mutation", Record<string, never>, { _id: string }>(
  "documents:write",
);

export interface TrapVerdict {
  panicked: string;
  message: string;
  later: string[];
  closed: string;
  rows: number;
  rowsAfterWrite: number;
}

self.onmessage = (event: MessageEvent<{ storageId: string; later: number }>) => {
  replyToWorkerRequest(trap(event.data.storageId, event.data.later));
};

async function settled(run: () => Promise<unknown>): Promise<{ code: string; message: string }> {
  try {
    await run();
    return { code: "ok", message: "" };
  } catch (error) {
    return {
      code: error instanceof EmbeddedError ? error.code : String(error),
      message: error instanceof Error ? error.message : String(error),
    };
  }
}

/** Arms the `--testkit` module's `testkit_panic` for the store at `path`. */
function arm(state: Worker, path: string): void {
  const instance = record(state.wasm)?.instance;
  if (!(instance instanceof WasmInstance)) throw new TypeError("not an opened WASM artifact");
  const panic = instance.raw.exports.testkit_panic;
  if (typeof panic !== "function")
    throw new TypeError("the WASM artifact exports no testkit_panic: build it with `--testkit`");
  const bytes = new TextEncoder().encode(path);
  Reflect.apply(panic, undefined, [instance.put(bytes), bytes.length]);
}

async function trap(storageId: string, later: number): Promise<TrapVerdict> {
  const { modules, storeSchema } = await loadWorkerFixture();
  const storagePath = `convex-embedded-${storageId}.db`;
  const open = () => Worker.open({ modules, storagePath, storeSchema, wasm: testkitWasm() });
  const first = await open();
  await first.runner.mutation(createDocument, {});
  await first.store.wal.fence.write();
  arm(first, storagePath);
  const panicked = await settled(() => first.store.identity.read());
  const calls = [
    () => first.store.identity.read(),
    () => first.store.wal.fence.write(),
    () => first.runner.mutation(createDocument, {}),
  ];
  const codes: string[] = [];
  for (let index = 0; index < later; index += 1) {
    codes.push((await settled(calls[index % calls.length])).code);
  }
  const closed = await settled(() => first.close());
  const second = await open();
  try {
    const rows = (await second.store.doc.count.read({ table: "documents" })) ?? 0;
    await second.runner.mutation(createDocument, {});
    const rowsAfterWrite = (await second.store.doc.count.read({ table: "documents" })) ?? 0;
    return {
      panicked: panicked.code,
      message: panicked.message,
      later: codes,
      closed: closed.code,
      rows,
      rowsAfterWrite,
    };
  } finally {
    await second.close();
  }
}
