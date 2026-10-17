import type { Case } from "./pairs";
import type { Host } from "./host";

const LETTERS = "abcdefghijklmnopqrstuvwxyz";
const CARDS = 50;

/** A note's id, made fresh for a case. */
async function note(host: Host): Promise<string> {
  return String(await host.calls.mutation("notes:create", {}));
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
    name: "list append (a/a)",
    workload: "items",
    async open(host) {
      const id = await note(host);
      const { items } = host;
      for (let n = 0; n < items; n += 1) await host.calls.mutation("notes:append", { id, n });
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
];
