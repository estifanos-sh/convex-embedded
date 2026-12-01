import { pack } from "virtual:convex-embedded";

import { WasmAddon } from "../../src/browser/addon";
import { WasmArtifact } from "../../src/browser/artifact";
import { Endpoint } from "../../src/browser/endpoint";
import { Opfs } from "../../src/browser/opfs";
import { Program } from "../../src/browser/program";
import { BrowserSlot } from "../../src/browser/slot";
import { ICU_DATA } from "../../src/lib/icu";
import { SlotGate, type SlotReport } from "./gate";

export type Told = { op: "done"; report: SlotReport } | { op: "failed"; error: string };

/**
 * The S1 gate in a dedicated worker, where the browser runs the store: the package's WASM module
 * over an OPFS store, each slot an OPFS file wrapped by the store's IndexedDB key.
 */
async function run(browser: string): Promise<SlotReport> {
  const path = `slot-${crypto.randomUUID().slice(0, 8)}`;
  const opfs = new Opfs();
  const program = new Program(
    await Program.compile(new URL("../../dist/wasm/index.wasm", import.meta.url)),
    new URL("../../dist/wasm/icu.wasm", import.meta.url),
    new URL("../../dist/wasm/cold.wasm", import.meta.url),
  );
  await opfs.database(path);
  const wasm = await WasmArtifact.open({ opfs, program });
  const placements = [
    {
      file: ICU_DATA.file,
      size: ICU_DATA.size,
      source: new URL("../../dist/icu/icu.dat", import.meta.url),
    },
    ...Object.entries(pack.files).map(([file, { size, url }]) => {
      if (url === undefined) throw new Error(`the pack file ${file} has no URL`);
      return { file, size, source: new URL(url, import.meta.url) };
    }),
    program.icu,
    program.cold,
  ];
  await opfs.install(path, placements, wasm.instance);
  try {
    return await new SlotGate({
      name: browser,
      Store: {
        open: async (...args) => {
          await opfs.database(args[0]);
          return wasm.artifact.module.Store.open(...args);
        },
      },
      path,
      slot: (at) => new BrowserSlot(at),
      reset: async (at) => {
        opfs.close();
        await opfs.delete(at);
        await opfs.install(at, placements, wasm.instance);
      },
      tear: async (at, name, size) => {
        const root = await navigator.storage.getDirectory();
        const file = await root.getFileHandle(`${at}-slot-${name}`);
        const bytes = new Uint8Array(await (await file.getFile()).arrayBuffer());
        const sized = async (write: (handle: unknown) => void) => {
          const handle: unknown = await Reflect.apply(
            Reflect.get(file, "createSyncAccessHandle"),
            file,
            [],
          );
          try {
            write(handle);
            Reflect.apply(Reflect.get(Object(handle), "flush"), handle, []);
          } finally {
            Reflect.apply(Reflect.get(Object(handle), "close"), handle, []);
          }
        };
        await sized((handle) =>
          Reflect.apply(Reflect.get(Object(handle), "truncate"), handle, [size]),
        );
        return async () =>
          sized((handle) => {
            Reflect.apply(Reflect.get(Object(handle), "truncate"), handle, [0]);
            Reflect.apply(Reflect.get(Object(handle), "write"), handle, [bytes, { at: 0 }]);
          });
      },
      strand: async (at, name) => {
        const root = await navigator.storage.getDirectory();
        const apart = `${at}-slot-${name}.filling`;
        await root.getFileHandle(apart, { create: true });
        return async () =>
          root.getFileHandle(apart).then(
            () => true,
            () => false,
          );
      },
      lose: async (at) => {
        const opening = indexedDB.open("convex-embedded-slots", 1);
        const database = await new Promise<IDBDatabase>((resolve, reject) => {
          opening.onsuccess = () => resolve(opening.result);
          opening.onerror = () => reject(opening.error);
        });
        try {
          const deleting = database.transaction("keys", "readwrite").objectStore("keys").delete(at);
          await new Promise<void>((resolve, reject) => {
            deleting.onsuccess = () => resolve();
            deleting.onerror = () => reject(deleting.error);
          });
        } finally {
          database.close();
        }
      },
      copy: async (at, to) => {
        opfs.close();
        const root = await navigator.storage.getDirectory();
        const names: string[] = [];
        for await (const name of root.keys()) names.push(name);
        for (const name of names) {
          if (!name.startsWith(at) || name.includes("-slot-") || name.startsWith(to)) continue;
          const bytes = new Uint8Array(
            await (await (await root.getFileHandle(name)).getFile()).arrayBuffer(),
          );
          const copy = await root.getFileHandle(`${to}${name.slice(at.length)}`, { create: true });
          const writable = await copy.createWritable();
          await writable.write(bytes);
          await writable.close();
        }
        await opfs.install(to, placements, wasm.instance);
      },
      place: async () => ({ root: pack.root, files: [] }),
      endpoint: (store) => {
        if (!(store instanceof WasmAddon)) throw new Error("slot: the store is not the module's");
        const opened = Endpoint.open(
          store,
          { contract: "slot", schema: "0" },
          undefined,
          () => undefined,
        );
        const { key } = opened;
        opened.close();
        return key;
      },
    }).run();
  } finally {
    opfs.close();
    await opfs.delete(path).catch(() => undefined);
    await opfs.delete(`${path}-copy`).catch(() => undefined);
  }
}

addEventListener("message", (event: MessageEvent<string>) => {
  run(event.data).then(
    (report) => postMessage({ op: "done", report } satisfies Told),
    (error: unknown) =>
      postMessage({
        op: "failed",
        error: error instanceof Error ? `${error.message}\n${error.stack ?? ""}` : String(error),
      } satisfies Told),
  );
});
