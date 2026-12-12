/**
 * The `panicked` row ({@link Unwind}): the core panics inside an exchange, outside any store job,
 * in a Node or Bun process that loads the addon built with the bench's counters
 * (`cargo build -p node --features heap`), which alone exports `panicNext`. Run as
 * `<runtime> panicked.ts <addon> <dir>`, it prints one JSON line: what that exchange, a later
 * exchange and a later call answered, and whether the store opened again. A process the panic
 * aborted prints nothing and exits by its signal, which `--race panicked` reports red.
 */
import { randomBytes } from "node:crypto";
import { join } from "node:path";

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
if (addon === undefined || dir === undefined) throw new Error("usage: panicked.ts <addon> <dir>");
const loaded = { exports: {} };
process.dlopen(loaded, addon);
const Store: unknown = Reflect.get(loaded.exports, "Store");
const path = join(dir, "store.db");
const key = randomBytes(32);
const open = (): object =>
  Object(
    Reflect.apply(Reflect.get(Object(Store), "open"), Store, [
      path,
      randomBytes(32),
      key,
      performance.now(),
      Date.now(),
    ]),
  );
const invoke = (store: object, name: string, args: unknown[]): unknown =>
  Reflect.apply(Reflect.get(store, name), store, args);
const exchange = (store: object) => () =>
  invoke(store, "exchange", [performance.now(), Date.now(), new Uint8Array(0)]);

const store = open();
const before = answered(exchange(store));
invoke(store, "panicNext", []);
const panicked = answered(exchange(store));
const after = answered(exchange(store));
const called = answered(() =>
  invoke(store, "call", [performance.now(), Date.now(), new Uint8Array(0)]),
);
const closed = answered(() => invoke(store, "close", [performance.now(), Date.now()]));
const again = open();
const reopened = answered(exchange(again));
invoke(again, "close", [performance.now(), Date.now()]);
process.stdout.write(`${JSON.stringify({ before, panicked, after, called, closed, reopened })}\n`);
