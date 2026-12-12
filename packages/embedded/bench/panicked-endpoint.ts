/**
 * The `panicked` row's endpoint case ({@link Unwind}): the addon's endpoint panics on its own
 * thread, in a Node or Bun process over the addon built with the bench's counters, which alone
 * exports `Endpoint.panicNext`. Run as `<runtime> panicked-endpoint.mjs <addon> <dir>` (esbuild
 * bundles it), it prints one JSON line: whether the endpoint reported its end, and what a later
 * order answered, through the host's own `Peer`, which fails the store. A process the panic aborted prints nothing.
 */
import { join } from "node:path";

import { FileSlot } from "../src/node/slot";
import { CURRENT_WIRE_CONTRACT_ID } from "../src/contract/wire";
import { NativeStore, type NativeArtifactStore } from "../src/storage/native";
import { Peer, type NativeEndpoints } from "../src/storage/peer";
import type { Unwind } from "../../../docs/spec/storage/end.md";

type Answered =
  | { kind: "answered" }
  | { kind: "code"; code: string }
  | { kind: "untyped"; error: string };

const answered = (work: () => unknown): Answered => {
  try {
    work();
    return { kind: "answered" };
  } catch (error) {
    const message = String(Reflect.get(Object(error), "message"));
    try {
      const code: unknown = Reflect.get(Object(JSON.parse(message)), "code");
      if (typeof code === "string") return { kind: "code", code };
    } catch {}
    return { kind: "untyped", error: message.slice(0, 300) };
  }
};

const [addon, dir] = process.argv.slice(2);
if (addon === undefined || dir === undefined)
  throw new Error("usage: panicked-endpoint <addon> <dir>");
const loaded = { exports: {} };
process.dlopen(loaded, addon);
const Store = Reflect.get(loaded.exports, "Store") as NativeArtifactStore;
const Endpoint: unknown = Reflect.get(loaded.exports, "Endpoint");
let raw: unknown;
const captured: NativeArtifactStore = {
  open: async (...args: Parameters<NativeArtifactStore["open"]>) => {
    raw = await Store.open(...args);
    return raw as Awaited<ReturnType<NativeArtifactStore["open"]>>;
  },
};
const path = join(dir, "store.db");
const store = await NativeStore.open(captured, path, new FileSlot(path), "panicked", path);
await store.remote.network(false);
await store.remote.start({
  url: "https://panicked.convex.cloud",
  schemaHash: "panicked",
  moduleGraphHash: "panicked",
  contractId: CURRENT_WIRE_CONTRACT_ID,
});
await new Promise<void>((resolve) => {
  if (store.host.device.get() !== undefined) return resolve();
  const stop = store.host.device.subscribe((key) => {
    if (key === undefined) return;
    stop();
    resolve();
  });
});
const heard: string[] = [];
let opened: object | undefined;
let failed!: (code: string) => void;
const failure = new Promise<string>((resolve) => (failed = resolve));
const peer = new Peer(
  raw,
  {
    open: (...args) => {
      const [held, contract, schema, relay, reports] = args;
      opened = Object(
        Reflect.apply(Reflect.get(Object(Endpoint), "open"), Endpoint, [
          held,
          contract,
          schema,
          relay,
          (report: unknown) => {
            heard.push(String(Reflect.get(Object(report), "kind")));
            reports(report);
          },
        ]),
      );
      return opened as ReturnType<NativeEndpoints["open"]>;
    },
  },
  {
    give: () => undefined,
    fail: (error) => failed(String(Reflect.get(Object(error), "code"))),
  },
  store.host,
);
peer.listen("panicked", "0", undefined);
const endpoint = opened ?? {};
const order = (name: string, args: unknown[]) => () =>
  Reflect.apply(Reflect.get(endpoint, name), endpoint, args);
const before = answered(order("network", []));
const armed = answered(order("panicNext", []));
const storeFailed = await Promise.race([
  failure,
  new Promise<string>((resolve) => setTimeout(() => resolve("hung"), 5000)),
]);
const after = answered(order("network", []));
await store.close();
process.stdout.write(`${JSON.stringify({ before, armed, heard, storeFailed, after })}\n`);
