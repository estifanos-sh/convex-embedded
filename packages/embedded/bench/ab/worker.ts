import { makeFunctionReference } from "convex/server";
import { embeddedManifest, embeddedSchema, localModules, pack } from "virtual:convex-embedded";

import { embeddedIdentity } from "virtual:convex-embedded/identity";

import { WasmArtifact, type WasmSource } from "../../src/browser/artifact";
import { Opfs } from "../../src/browser/opfs";
import { Program } from "../../src/browser/program";
import { BrowserTransfer } from "../../src/browser/transfer";
import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../../src/contract/wire";
import { ICU_DATA } from "../../src/lib/icu";
import { tables } from "../../src/runtime/tables";
import { ProcessClient } from "../../src/runtime/process";
import { NativeStore } from "../../src/storage/native";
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
 * package's WASM module over an OPFS store, opened as the product's worker opens one, and each
 * case's pair interleaved over it.
 */
class AbWorker {
  async run(ask: Ask, tell: (told: Told) => void): Promise<void> {
    const source: WasmSource = {
      wasm: new URL("../../dist/wasm/index.wasm", import.meta.url),
      memory: new URL("../../dist/wasm/memory.json", import.meta.url),
      icu: new URL("../../dist/wasm/icu.wasm", import.meta.url),
    };
    const path = `ab-${crypto.randomUUID().slice(0, 8)}`;
    const opfs = new Opfs();
    const program = await Program.open(source);
    await opfs.database(path, program.metadata.files);
    const wasm = await WasmArtifact.open(source, { opfs, program });
    await opfs.install(
      path,
      [
        {
          file: ICU_DATA.file,
          size: ICU_DATA.size,
          source: new URL("../../dist/icu/icu.dat", import.meta.url),
        },
        ...Object.entries(pack.files).map(([file, { size, url }]) => {
          if (url === undefined) throw new Error(`the pack file ${file} has no URL`);
          return { file, size, source: new URL(url, import.meta.url) };
        }),
      ],
      (file) => wasm.instance.verify(file),
    );
    const store = await NativeStore.open(
      wasm.module.Store,
      new BrowserTransfer(),
      new WhatwgDialer(),
      path,
      path,
      EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
    );
    const client = new ProcessClient({
      localModules,
      moduleGraphHash: embeddedIdentity.moduleGraphHash,
      store: {
        manifest: embeddedManifest,
        place: async () => ({ root: pack.root, files: [] }),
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
          watch: (name, args, onUpdate = () => undefined) => {
            const watch = client.watch(makeFunctionReference<"query">(name), args);
            return watch.onUpdate(() => onUpdate(watch.localQueryResult()));
          },
        },
        read: async (table, id) =>
          (await store.doc.read(table, [id], ["doc"], false))[0]?.doc ?? null,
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
