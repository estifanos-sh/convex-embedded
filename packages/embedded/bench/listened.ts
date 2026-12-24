/**
 * The `listened` row ({@link Reopen}, {@link Connection}): a store that ends corrupt and reopens in
 * place, in a Node or Bun process that loads the addon built with the bench's counters
 * (`cargo build -p node --features heap`), whose `Host` alone exports `corrupt`. The core listens
 * over the host's own endpoint before its store ends and again once reopened. Run as
 * `<runtime> listened.mjs <addon> <dir>` (esbuild bundles it), it prints one JSON line: whether the
 * core's report named its endpoint open before the end, and after it once `TURNS` calls were
 * answered, each a turn of the host's loop.
 */
import { randomBytes } from "node:crypto";
import { join } from "node:path";
import { MessageChannel } from "node:worker_threads";

import { StoreEndedError } from "../src/lib/error";
import { HostCore, type NativeHosted, type NativeHosts } from "../src/node/core";
import { FileSlot } from "../src/node/slot";
import { Host } from "../src/storage/host";
import type { Reopen, Sync } from "../../../docs/spec/storage/end.md";
import type { Connection } from "../../../docs/spec/sync/peers.yaml";

const TURNS = 50;

const [addon, dir] = process.argv.slice(2);
if (addon === undefined || dir === undefined) throw new Error("usage: listened.mjs <addon> <dir>");
const loaded = { exports: {} };
process.dlopen(loaded, addon);
const hosts: NativeHosts = Object(Reflect.get(loaded.exports, "Host"));
const path = join(dir, "store.db");

// The host's effects callback is weak: a referenced port holds the process while a call is out.
const held = new MessageChannel();
held.port1.on("message", () => undefined);
let hosted: NativeHosted | undefined;
const host = new Host("Bench", new FileSlot(path));
const core = await HostCore.open(
  {
    open: async (...args) => (hosted = await hosts.open(...args)),
    delete: async (at) => await hosts.delete(at),
  },
  host,
  path,
  "",
  "",
  randomBytes(32),
);
const { client } = core;
client.give({ kind: "observe", peers: true, keys: false, spans: false });
client.give({ kind: "network", online: false });
await client.ask({
  kind: "start",
  options: {
    url: "http://127.0.0.1:1",
    schemaHash: "",
    moduleGraphHash: "",
    contractId: "",
    label: "Bench",
  },
});
let open = false;
host.peers.subscribe(() => {
  open = host.peers.get()?.report.head?.endpoint ?? open;
});
/**
 * Whether the core's reports name its endpoint open, `TURNS` turns on. The ended instance refuses a
 * call that meets it before the reopen ({@link Sync}).
 */
const listens = async (): Promise<boolean> => {
  for (let turn = 0; turn < TURNS; turn += 1)
    await client.ask({ kind: "flush" }).catch((error: unknown) => {
      if (!(error instanceof StoreEndedError)) throw error;
    });
  return open;
};
const before = await listens();
const corrupt: unknown = Reflect.get(Object(hosted), "corrupt");
if (typeof corrupt !== "function") throw new Error("the addon's Host exports no corrupt");
Reflect.apply(corrupt, hosted, []);
const after = await listens();
await core.close();
held.port1.close();
process.stdout.write(`${JSON.stringify({ before, after })}\n`);
