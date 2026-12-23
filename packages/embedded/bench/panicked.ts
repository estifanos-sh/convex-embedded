/**
 * The `panicked` row ({@link Unwind}, {@link Failed}): the core panics on the host loop's pass,
 * outside any store job, in a Node or Bun process that loads the addon built with the bench's
 * counters (`cargo build -p node --features heap`), whose `Host` alone exports `panicNext`. Run
 * as `<runtime> panicked.mjs <addon> <dir>` (esbuild bundles it), it prints one JSON line: what a
 * call answered before the panic, what the store reported as the pass failed, what a later call
 * and the close answered, and whether the store opened again. A process the panic aborted prints
 * nothing and exits by its signal, which `--race gates --rows host` reports red.
 */
import { randomBytes } from "node:crypto";
import { join } from "node:path";
import { MessageChannel } from "node:worker_threads";

import { CallPort, reply } from "../src/storage/call";
import type { NativeHosted, NativeHosts } from "../src/node/core";
import type { Unwind } from "../../../docs/spec/storage/end.md";
import type { Failed } from "../../../docs/spec/runtime/host.yaml";

type Answered =
  | { kind: "answered" }
  | { kind: "code"; code: string }
  | { kind: "untyped"; error: string };

const answered = async (work: () => Promise<unknown>): Promise<Answered> => {
  try {
    await work();
    return { kind: "answered" };
  } catch (error) {
    // A host's rejection carries its failure as the message.
    const message = String(Reflect.get(Object(error), "message"));
    try {
      const bridged: unknown = Reflect.get(Object(JSON.parse(message)), "code");
      if (typeof bridged === "string") return { kind: "code", code: bridged };
    } catch {}
    // An Embedded error's code is its data's, never its own (docs/spec/errors/codes.yaml, Typed).
    const code: unknown = Reflect.get(Object(Reflect.get(Object(error), "data")), "code");
    if (typeof code === "string") return { kind: "code", code };
    return { kind: "untyped", error: message.slice(0, 300) };
  }
};

const [addon, dir] = process.argv.slice(2);
if (addon === undefined || dir === undefined) throw new Error("usage: panicked.mjs <addon> <dir>");
const loaded = { exports: {} };
process.dlopen(loaded, addon);
const Host = Reflect.get(loaded.exports, "Host") as NativeHosts;
const path = join(dir, "store.db");
const key = randomBytes(32);

/** A store on the host, and the first failure its effects reported. */
const open = async (): Promise<{ hosted: NativeHosted; failed: Promise<Answered> }> => {
  const reported = Promise.withResolvers<Answered>();
  const hosted = await Host.open(path, "", "", key, (bytes) => {
    void answered(async () => reply(bytes, () => undefined)).then((said) => {
      if (said.kind !== "answered") reported.resolve(said);
    });
  });
  return { hosted, failed: reported.promise };
};
const identity = (hosted: NativeHosted) =>
  new CallPort({
    call: (request, tail) => hosted.call(request, tail),
    close: () => hosted.close(),
  }).identity();

const { hosted, failed } = await open();
const before = await answered(() => identity(hosted).read());
const panicking = Reflect.get(hosted, "panicNext");
if (typeof panicking !== "function") throw new Error("the addon's Host exports no panicNext");
// The host's effects callback is weak: a referenced port holds the process until the failure lands.
const held = new MessageChannel();
held.port1.on("message", () => undefined);
Reflect.apply(panicking, hosted, []);
await answered(() => identity(hosted).read());
const panicked = await failed;
held.port1.close();
const after = await answered(() => identity(hosted).read());
const closed = await answered(() => hosted.close());
const again = await open();
const reopened = await answered(() => identity(again.hosted).read());
await again.hosted.close();
process.stdout.write(`${JSON.stringify({ before, panicked, after, closed, reopened })}\n`);
