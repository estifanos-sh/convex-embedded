/**
 * What a rich text's marks cost a read of its `B` on the deployment (the quadratics audit's C8):
 * a text of `10 * marks` scalars in runs of ten typed at scattered places, a mark over every
 * ten, persisted and read again with every order page unloaded, as a batch's compile and a hosted
 * read open it. The order lookups the reads make are counted: they must grow with the marks, not
 * with the marks times the pages their ends stand in.
 */
import type { MutationCtx } from "../../src/component/server";
import { Bytes } from "../../src/component/sequenced/bytes";
import { Branch } from "../../src/component/sequenced/branch";
import { Compile, type Compiled, type Written } from "../../src/component/sequenced/compile";
import { Store } from "../../src/component/sequenced/store";
import { Tops } from "../../src/component/sequenced/tops";
import { Writer } from "../../src/sequence/id";
import { type Change, resolvedBytes } from "../../src/sequence/op";
import { FOLD } from "../../src/sequence/v2/integrate";
import { Mint } from "../../src/sequence/v2/mint";
import type { Edit } from "../../src/sequence/v2/ops";
import { Order } from "../../src/sequence/v2/order";
import { encodeRoots } from "../../src/sequence/v2/roots";
import { Text } from "../../src/sequence/v2/text";
import { Hashes } from "../../src/sequence/v2/view";
import { Deployment, type Spent } from "./deployment";
import type { HeadReads } from "./composite";

const FIELD = "markread";

export class MarkRead {
  /** Run `work` counting the order lookups by id and by rank it makes. */
  static async #counted<T>(work: () => Promise<T>): Promise<{ out: T; lookups: number }> {
    const { locate, seekVisible } = Order.prototype;
    let lookups = 0;
    Order.prototype.locate = function (this: Order, ...args: Parameters<Order["locate"]>) {
      lookups += 1;
      return locate.apply(this, args);
    };
    Order.prototype.seekVisible = function (
      this: Order,
      ...args: Parameters<Order["seekVisible"]>
    ) {
      lookups += 1;
      return seekVisible.apply(this, args);
    };
    try {
      const out = await work();
      return { out, lookups };
    } finally {
      Order.prototype.locate = locate;
      Order.prototype.seekVisible = seekVisible;
    }
  }

  static async #fill(deployment: Deployment, marks: number): Promise<void> {
    const writer = Writer.replica("markread");
    const text = Text.rich(0);
    const mint = new Mint(writer, 0);
    let seq = 0;
    const record = (changes: Change[]): void => {
      seq += 1;
      const placing = { writer, base: seq - 1, pin: 0, own: true, names: false };
      const edits = text.clone().resolve(changes, { ...placing, seq: FOLD }, mint);
      const op = { next: 0 };
      for (const edit of edits) text.place(edit, { ...placing, seq, names: true }, op);
    };
    for (let at = 0; at < marks; at++)
      record([{ kind: "insert", rank: (at * 7919) % (10 * at + 1), text: "abcdefghij" }]);
    for (let at = 0; at < marks; at++)
      record([
        {
          kind: "mark",
          from: 10 * at,
          to: 10 * at + 3,
          key: at % 2 === 0 ? "b" : "i",
          value: true,
          covers: [],
        },
      ]);
    await deployment.run("fill", async (ctx: MutationCtx) => {
      const store = new Store(ctx.db, FIELD, "", 1);
      const roots = text.persist(store, new Hashes());
      await store.flush();
      await Tops.write(ctx.db, FIELD, 1, Bytes.buffer(encodeRoots(roots)), store.pages, true);
    });
  }

  /**
   * The same text, a character typed at its end and compiled as a Head: what `Compile.of` reads
   * against the first compile's alone and against two separate compiles, and how many of its
   * outputs differ from the separate compiles' bytes (`Kinds3.headReads` counts the same for a list).
   */
  static async head(marks: number): Promise<HeadReads> {
    const deployment = new Deployment();
    await MarkRead.#fill(deployment, marks);
    const writer = Writer.replica("reader");
    const head = Writer.head(writer, 1);
    const record = (edits: readonly Edit[] | undefined) => ({
      counter: 1,
      clock: 0,
      since: 1,
      fields: [
        {
          field: new TextEncoder().encode(FIELD),
          base: 1,
          edits: { kind: "resolved" as const, edits: edits ?? [] },
        },
      ],
    });
    const measure = async (
      work: (ctx: MutationCtx, write: Written) => Promise<void>,
    ): Promise<Spent> =>
      (
        await deployment.run("head", async (ctx: MutationCtx) => {
          const based = await new Branch(ctx.db, FIELD).read(writer, 1, []);
          await work(ctx, {
            field: FIELD,
            kind: { kind: "rich" },
            base: {
              base: 1,
              text: based.text,
              frame: Bytes.buffer(based.frame),
              folded: 0,
              pin: 0,
              needs: 0,
              marks: based.marks,
            },
            written: {
              text: `${based.text}x`,
              marks: (based.marks ?? []).map(({ from, to, key, value }) => ({
                from,
                to,
                key,
                value,
              })),
            },
          });
        })
      ).spent;
    const pages = (spent: Spent): number =>
      (spent.tables.get("orderPages")?.docs ?? 0) + (spent.tables.get("viewPages")?.docs ?? 0);
    let first: Edit[] = [];
    let second: Edit[] = [];
    let of: Compiled | undefined;
    let merged: Compiled | undefined;
    const base = await measure(async () => {});
    const once = await measure(async (ctx, write) => {
      first = (await Compile.text(ctx.db, write, writer, new Mint(writer, 0))).edits;
    });
    const twice = await measure(async (ctx, write) => {
      first = (await Compile.text(ctx.db, write, writer, new Mint(writer, 0))).edits;
      second = (await Compile.text(ctx.db, write, writer, new Mint(head, 0))).edits;
    });
    const single = await measure(async (ctx, write) => {
      of = await Compile.of(ctx.db, record(undefined), writer, [write]);
    });
    await measure(async (ctx, write) => {
      merged = await Compile.of(ctx.db, record(first), writer, [write]);
    });
    const same = (queued: Compiled | undefined, outcome: string, edits: Edit[]): number =>
      queued?.outcome === outcome &&
      Bytes.equal(queued.queued[0]?.changes ?? new Uint8Array(), resolvedBytes(edits))
        ? 0
        : 1;
    return {
      pages: {
        of: pages(single) - pages(base),
        once: pages(once) - pages(base),
        twice: pages(twice) - pages(base),
      },
      documents: {
        of: single.documentsRead - base.documentsRead,
        once: once.documentsRead - base.documentsRead,
        twice: twice.documentsRead - base.documentsRead,
      },
      mismatches: same(of, "head", second) + same(merged, "merge", first),
    };
  }

  /** The order lookups a batch's read of `B` and its compile make in a text of `marks` marks. */
  static async reads(marks: number): Promise<{ read: number; compile: number }> {
    const deployment = new Deployment();
    await MarkRead.#fill(deployment, marks);
    const writer = Writer.replica("reader");
    const { out: based, lookups: read } = await MarkRead.#counted(async () => {
      const { result } = await deployment.run("read", (ctx: MutationCtx) =>
        new Branch(ctx.db, FIELD).read(writer, 1, []),
      );
      return result;
    });
    const { lookups: compile } = await MarkRead.#counted(async () => {
      const { result } = await deployment.run("compile", (ctx: MutationCtx) =>
        Compile.text(
          ctx.db,
          {
            field: FIELD,
            kind: { kind: "rich" },
            base: {
              base: 1,
              text: based.text,
              frame: Bytes.buffer(based.frame),
              folded: 0,
              pin: 0,
              needs: 0,
              marks: based.marks,
            },
            written: { text: `x${based.text}`, marks: [] },
          },
          writer,
          new Mint(writer, 0),
        ),
      );
      return result;
    });
    return { read, compile };
  }
}
