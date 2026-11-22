import { createHash } from "node:crypto";
import {
  chmodSync,
  copyFileSync,
  existsSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  rmSync,
  truncateSync,
  writeFileSync,
} from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { basename, dirname, join } from "node:path";

import { FileSlot } from "../../src/node/slot";
import { benchApplication } from "../linear/application";
import { Artifact } from "../../src/storage/artifact";
import type { CoreAddon } from "../../src/storage/loop";
import { SlotGate } from "./gate";

/** The addon's endpoint, which opens under its store's key. */
function endpoint(module: unknown, store: CoreAddon): Uint8Array {
  const Endpoint: unknown = Reflect.get(Object(module), "Endpoint");
  const open: unknown = Reflect.get(Object(Endpoint), "open");
  if (typeof open !== "function") throw new Error("slot: the addon has no Endpoint.open");
  const opened: unknown = Reflect.apply(open, Endpoint, [
    store,
    "slot",
    "0",
    undefined,
    () => undefined,
  ]);
  const key: unknown = Reflect.get(Object(opened), "key");
  const close: unknown = Reflect.get(Object(opened), "close");
  if (typeof close === "function") Reflect.apply(close, opened, []);
  if (!(key instanceof Uint8Array)) throw new Error("slot: the endpoint named no key");
  return key;
}

/** The S1 gate in this Node or Bun process, over the addon `CONVEX_EMBEDDED_NATIVE` names. */
const addon = process.env.CONVEX_EMBEDDED_NATIVE;
const out = process.env.EMBEDDED_SLOT_OUT;
if (addon === undefined) throw new Error("slot: CONVEX_EMBEDDED_NATIVE names no addon");
const module: unknown = createRequire(import.meta.url)(addon);
const artifact = Artifact.decode(module, addon);
const directory = mkdtempSync(join(tmpdir(), "bench-slot-"));
try {
  const report = await new SlotGate({
    name: typeof Reflect.get(globalThis, "Bun") === "object" ? "bun" : "node",
    Store: artifact.module.Store,
    path: join(directory, "embedded.store"),
    slot: (path) => new FileSlot(path),
    reset: async (path) => {
      await artifact.module.Store.delete?.(path);
      await new FileSlot(path).clear();
    },
    tear: async (path, name, size) => {
      const slot = `${path}-slot-${name}`;
      const bytes = readFileSync(slot);
      truncateSync(slot, size);
      return async () => writeFileSync(slot, bytes, { mode: 0o600 });
    },
    strand: async (path, name) => {
      const apart = `${path}-slot-${name}.filling`;
      writeFileSync(apart, new Uint8Array(32), { mode: 0o600 });
      return async () => existsSync(apart);
    },
    copy: async (path, to) => {
      const name = basename(path);
      for (const file of readdirSync(dirname(path)))
        if (file.startsWith(name) && !file.includes("-slot-"))
          copyFileSync(join(dirname(path), file), `${to}${file.slice(name.length)}`);
    },
    unavailable: async (path, name) => {
      const slot = `${path}-slot-${name}`;
      chmodSync(slot, 0);
      return async () => chmodSync(slot, 0o600);
    },
    files: async (path) => {
      const name = basename(path);
      const digests = new Map<string, string>();
      for (const file of readdirSync(dirname(path)))
        if (file.startsWith(name) && !file.includes("-slot-") && !file.startsWith(`${name}-copy`))
          digests.set(
            file,
            createHash("sha256")
              .update(readFileSync(join(dirname(path), file)))
              .digest("hex"),
          );
      return digests;
    },
    endpoint: (store) => endpoint(module, store),
    place: async () => {
      const { bundle } = benchApplication();
      return { root: bundle.root, files: [], icu: bundle.icu };
    },
  }).run();
  for (const row of report.rows) console.log(JSON.stringify(row));
  if (out !== undefined) writeFileSync(out, JSON.stringify(report, null, 2));
  if (report.failures.length > 0) {
    console.error(report.failures.join("\n"));
    process.exitCode = 1;
  }
} finally {
  rmSync(directory, { recursive: true, force: true });
}
