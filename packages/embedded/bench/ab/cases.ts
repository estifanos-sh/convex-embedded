import { Reader } from "../../src/lib/reader";
import { Writer } from "../../src/lib/writer";
import { Value } from "../../src/runtime/value";
import type { Case } from "./pairs";
import type { Host } from "./host";

const LETTERS = "abcdefghijklmnopqrstuvwxyz";
const CARDS = 50;

/**
 * Refuses unless the note's list holds `0` to `count - 1` in order: every append carried the
 * items it read back as the page's records, which the store expanded.
 */
async function held(host: Host, id: string, count: number): Promise<void> {
  const def = host.schema.get("notes");
  if (def === undefined) throw new Error("the bench application declares no notes");
  const doc = await host.read(def.name, id);
  const items = typeof doc === "object" && doc !== null && "items" in doc ? doc.items : undefined;
  const ns = Array.isArray(items) ? items.map((item: unknown) => Value.plain(item)?.n) : [];
  if (ns.length !== count || ns.some((n, at) => n !== at))
    throw new Error(`the note holds ${ns.length} items out of order, not 0 to ${count - 1}`);
}

/** A note's id, made fresh for a case. */
async function note(host: Host): Promise<string> {
  return String(await host.calls.mutation("notes:create", {}));
}

/** A read of the first `limit` of `cards` cards, through the product: a page when it spans the table, an item at 1. */
function reading(name: string, cards: number, limit: number): Case<Host> {
  return {
    name,
    workload: "page",
    async open(host) {
      for (let n = 0; n < cards; n += 1)
        await host.calls.mutation("cards:seed", n % 2 === 0 ? { n, note: `note ${n}` } : { n });
      const read = () => host.calls.query("cards:page", { limit });
      return { a: read, b: read };
    },
  };
}

/**
 * Every case the harness runs. The three operations race themselves (`a` and `b` the same call),
 * so each host reports what a keystroke, a list append and a page read cost through the product,
 * and the interval a move must clear there; a lane adds the pair of each move it measures.
 */
export const CASES: readonly Case<Host>[] = [
  {
    name: "keystroke (a/a)",
    workload: "text",
    async open(host) {
      const id = await note(host);
      let at = 0;
      const type = () =>
        host.calls.mutation("notes:type", { id, text: LETTERS[at++ % LETTERS.length] });
      return { a: type, b: type };
    },
  },
  {
    // The keystroke with a watch on the note: each operation commits, reruns the watch and
    // resolves behind the watch's answer, so its counts hold one rerun and its commit.
    name: "watched keystroke (a/a)",
    workload: "text",
    async open(host) {
      const id = await note(host);
      const stop = host.calls.watch("notes:text", { id });
      let at = 0;
      const type = () =>
        host.calls.mutation("notes:type", { id, text: LETTERS[at++ % LETTERS.length] });
      return { a: type, b: type, close: async () => stop() };
    },
  },
  {
    name: "list append (a/a)",
    workload: "items",
    async open(host) {
      const id = await note(host);
      const { items } = host;
      for (let n = 0; n < items; n += 1) await host.calls.mutation("notes:append", { id, n });
      await held(host, id, items);
      let n = items;
      const append = () => host.calls.mutation("notes:append", { id, n: n++ });
      return { a: append, b: append };
    },
  },
  {
    name: "page read (a/a)",
    workload: "page",
    async open(host) {
      for (let n = 0; n < CARDS; n += 1)
        await host.calls.mutation("cards:seed", n % 2 === 0 ? { n, note: `note ${n}` } : { n });
      const read = () => host.calls.query("cards:page", { limit: CARDS });
      return { a: read, b: read };
    },
  },
  {
    // A watch opened on a page and stopped once it answers: the run the core starts for it, its
    // answer's publication and the watch's close, through the product.
    name: "page subscribe (a/a)",
    workload: "page",
    async open(host) {
      for (let n = 0; n < CARDS; n += 1)
        await host.calls.mutation("cards:seed", n % 2 === 0 ? { n, note: `note ${n}` } : { n });
      const subscribe = () =>
        new Promise<void>((resolve) => {
          let answered = false;
          const stop = host.calls.watch("cards:page", { limit: CARDS }, (value) => {
            if (answered || value === undefined) return;
            answered = true;
            queueMicrotask(() => {
              stop();
              resolve();
            });
          });
        });
      return { a: subscribe, b: subscribe };
    },
  },
  reading("reads: page of 50 (a/a)", 50, 50),
  reading("reads: page of 500 (a/a)", 500, 500),
  reading("reads: item of 50 (a/a)", 50, 1),
  reading("reads: item of 500 (a/a)", 500, 1),
  {
    // A list the handler read and appended to, written as the store reads it: each item the read
    // answered carried back as the page's records (`Writer.stored`), or encoded again.
    name: "list write: encode / page records",
    workload: "items",
    local: true,
    async open(host) {
      const id = await note(host);
      for (let n = 0; n < host.items; n += 1) await host.calls.mutation("notes:append", { id, n });
      const def = host.schema.get("notes");
      if (def === undefined) throw new Error("the bench application declares no notes");
      const read = await host.read(def.name, id);
      const items = typeof read === "object" && read !== null && "items" in read ? read.items : [];
      const written = { items: [...(Array.isArray(items) ? items : []), { n: -1 }] };
      const encode = () => Writer.encode((out) => out.value(written));
      const copy = () => Writer.encode((out) => out.stored(written));
      return {
        a: encode,
        b: copy,
        same: (a, b) =>
          a instanceof Uint8Array &&
          b instanceof Uint8Array &&
          Value.equal(new Reader(a).value(), new Reader(b).value()) &&
          Value.equal(new Reader(a).held().value, new Reader(b).held().value),
        crossed: { a: encode().length, b: copy().length },
      };
    },
  },
];
