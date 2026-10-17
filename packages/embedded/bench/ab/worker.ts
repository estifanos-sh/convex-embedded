import { makeFunctionReference } from "convex/server";
import { embeddedManifest, embeddedSchema, localModules, modules } from "virtual:convex-embedded";
import { embeddedIdentity } from "virtual:convex-embedded/identity";

import { WasmArtifact, type WasmSource } from "../../src/browser/artifact";
import { Opfs } from "../../src/browser/opfs";
import { Program } from "../../src/browser/program";
import { WasmStore } from "../../src/browser/store";
import type { ThreadWorker } from "../../src/browser/threads";
import { BrowserTransfer } from "../../src/browser/transfer";
import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../../src/contract/wire";
import { tables } from "../../src/runtime/database";
import { ProcessClient } from "../../src/runtime/process";
import { Store } from "../../src/storage/store";
import { WhatwgDialer } from "../../src/storage/whatwg";
import { CASES } from "./cases";
import type { Host } from "./host";
import { Pairs, type Paired } from "./pairs";

/** What the page asks the worker to run. */
export interface Ask {
  readonly host: string;
  readonly cases: readonly string[] | null;
  readonly rounds: number;
  readonly items: number;
}

export type Told = { op: "row"; row: Paired } | { op: "done" } | { op: "failed"; error: string };

/**
 * The A/B harness in a dedicated worker, where the browser runs the store and the runtime: the
 * package's WASM module over an OPFS store, opened as the product's worker opens one, its
 * maintenance stepped as the store asks, and each case's pair interleaved over it.
 */
class AbWorker {
  async run(ask: Ask, tell: (told: Told) => void): Promise<void> {
    const source: WasmSource = {
      wasm: new URL("../../dist/wasm/index.wasm", import.meta.url),
      memory: new URL("../../dist/wasm/memory.json", import.meta.url),
      worker: (): ThreadWorker =>
        new Worker(new URL("../../dist/thread/browser-worker.mjs", import.meta.url), {
          type: "module",
        }),
    };
    const path = `ab-${crypto.randomUUID().slice(0, 8)}`;
    const opfs = new Opfs();
    const program = await Program.open(source);
    await opfs.database(path, program.metadata.files);
    const wasm = await WasmArtifact.open(source, { opfs, program });
    const opened = await WasmStore.open(
      wasm.module.Store,
      new BrowserTransfer(),
      new WhatwgDialer(),
      path,
      path,
      EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
    );
    const store = new Store(opened);
    let pacing = false;
    const pace = async (budget: number): Promise<void> => {
      pacing = true;
      try {
        for (let frames = budget; frames > 0;) frames = (await store.maintenance.step(frames)).next;
      } finally {
        pacing = false;
      }
    };
    opened.due((frames) => {
      if (!pacing && frames > 0) void pace(frames);
    });
    const client = new ProcessClient({
      localModules,
      moduleGraphHash: embeddedIdentity.moduleGraphHash,
      store: {
        manifest: embeddedManifest,
        modules,
        schema: embeddedSchema.runtimeStoreSchema,
        delete: async () => undefined,
        open: async () => store,
      },
    });
    await client.open();
    try {
      const meter = { now: () => performance.now() };
      const host: Host = {
        name: ask.host,
        calls: {
          mutation: (name, args) => client.mutation(makeFunctionReference<"mutation">(name), args),
          query: (name, args) => client.query(makeFunctionReference<"query">(name), args),
        },
        read: async (table, id) => store.doc.read(table, [id], ["doc"], false)[0]?.doc ?? null,
        schema: tables(embeddedSchema.runtimeStoreSchema),
        meter,
        items: ask.items,
      };
      const pairs = new Pairs(meter, ask.rounds);
      for (const test of CASES) {
        if (ask.cases !== null && !ask.cases.some((name) => test.name.startsWith(name))) continue;
        tell({ op: "row", row: await pairs.run(ask.host, test, host) });
      }
    } finally {
      await client.close();
      opfs.close();
      await opfs.delete(path).catch(() => undefined);
    }
  }
}

addEventListener("message", (event: MessageEvent<Ask>) => {
  const tell = (told: Told) => postMessage(told);
  new AbWorker().run(event.data, tell).then(
    () => tell({ op: "done" }),
    (error: unknown) =>
      tell({
        op: "failed",
        error: error instanceof Error ? (error.stack ?? error.message) : String(error),
      }),
  );
});
