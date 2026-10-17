/**
 * A push's `B` over a text near the value bound (architecture v2 §2.1, D13): a text typed in one of
 * four shapes up to `size` characters, every version persisted through the component's own store
 * into an in-memory deployment that counts every transaction (`deployment.ts`), then `edits` more
 * versions, one an edit, collected as the floor trails the head. Every tenth edit a `B` at a recent
 * version is read and its run's write compiled, each one transaction, and ids of the head are
 * looked up at versions trailing it: one JSON line a shape, with what the reads spent and the most
 * `ids` rows one lookup read, early and late, which must not grow with the edits.
 */
import { Id, Writer } from "../../src/sequence/id";
import { Mint } from "../../src/sequence/v2/mint";
import { Tag } from "../../src/sequence/v2/tag";
import { Text } from "../../src/sequence/v2/text";
import { Hashes } from "../../src/sequence/v2/view";
import type { MutationCtx } from "../../src/component/server";
import { Base } from "../../src/component/sequenced/base";
import { Compile } from "../../src/component/sequenced/compile";
import { Ids } from "../../src/component/sequenced/ids";
import { Sweeps } from "../../src/component/sequenced/sweeps";
import { Secret } from "../../src/component/sequenced/secret";
import { Store } from "../../src/component/sequenced/store";
import { Tops } from "../../src/component/sequenced/tops";
import { Tracks } from "../../src/component/sequenced/tracks";
import { Bytes } from "../../src/component/sequenced/bytes";
import { encodeRoots } from "../../src/sequence/v2/roots";
import { Meter } from "../../src/component/meter";
import { Deployment, type Spent } from "./deployment";

const FIELD = "notes|n1|body";
const LETTERS = "abcdefghijklmnopqrstuvwxyz ";

/** xorshift64, as the shapes draw their places and words. */
class Rng {
  #state: bigint;

  constructor(seed: number) {
    this.#state = BigInt(seed) | 1n;
  }

  below(n: number): number {
    let state = this.#state;
    state ^= (state << 13n) & 0xffffffffffffffffn;
    state ^= state >> 7n;
    state ^= (state << 17n) & 0xffffffffffffffffn;
    this.#state = state;
    return Number(state % BigInt(Math.max(n, 1)));
  }
}

/** A text typed in one shape, an edit a seq. */
class Shape {
  readonly text = new Text(0);
  readonly writers: Writer[];
  readonly #clocks: number[];
  readonly #last: (Id | undefined)[];
  seq = 0;

  constructor(
    readonly kind: string,
    readonly rng: Rng,
  ) {
    const count = kind === "multi" ? 8 : 1;
    this.writers = Array.from({ length: count }, (_, at) => Writer.replica(`w${at}`));
    this.#clocks = this.writers.map(() => 0);
    this.#last = this.writers.map(() => undefined);
  }

  #word(len: number): string {
    let out = "";
    for (let at = 0; at < len; at++) out += LETTERS[this.rng.below(LETTERS.length)];
    return out;
  }

  #insert(writer: number, rank: number, text: string): Id {
    const left = rank === 0 ? undefined : this.text.order.seekVisible(rank - 1)?.id;
    const author = this.writers[writer] as Writer;
    const first = new Id(author, this.#clocks[writer] as number);
    this.#clocks[writer] = first.clock + text.length;
    this.seq += 1;
    this.text.apply(
      { kind: "text", op: { kind: "insert", left, first, text } },
      new Tag(this.seq, 0),
      undefined,
    );
    return new Id(author, first.clock + text.length - 1);
  }

  #delete(rank: number, len: number): void {
    const first = this.text.order.seekVisible(rank)?.id;
    const last = this.text.order.seekVisible(rank + len - 1)?.id;
    if (first === undefined || last === undefined) return;
    this.seq += 1;
    this.text.apply(
      { kind: "text", op: { kind: "delete", interval: { first, last } } },
      new Tag(this.seq, 0),
      undefined,
    );
  }

  step(): void {
    const visible = this.text.order.visible;
    if (this.kind === "sequential") this.#insert(0, visible, this.#word(1));
    else if (this.kind === "random")
      this.#insert(0, this.rng.below(visible + 1), this.#word(1 + this.rng.below(8)));
    else if (this.kind === "multi") {
      const writer = this.rng.below(this.writers.length);
      const last = this.#last[writer];
      const spot =
        last === undefined || this.rng.below(50) === 0 ? undefined : this.text.order.locate(last);
      const rank = spot === undefined ? this.rng.below(visible + 1) : spot.visible + 1;
      this.#last[writer] = this.#insert(writer, rank, this.#word(1));
    } else if (visible > 16 && this.rng.below(5) < 3) {
      const len = 1 + this.rng.below(6);
      this.#delete(this.rng.below(visible - len), len);
    } else this.#insert(0, this.rng.below(visible + 1), this.#word(2 + this.rng.below(10)));
  }
}

/** The most and the sum of what a set of transactions spent. */
class Tally {
  count = 0;
  readonly sum = { docs: 0, bytes: 0, queries: 0, ids: 0 };
  readonly most = { docs: 0, bytes: 0, queries: 0, ids: 0 };

  add(spent: Spent): void {
    const row = {
      docs: spent.documentsRead,
      bytes: spent.bytesRead,
      queries: spent.databaseQueries,
      ids: spent.tables.get("ids")?.docs ?? 0,
    };
    this.count += 1;
    for (const key of ["docs", "bytes", "queries", "ids"] as const) {
      this.sum[key] += row[key];
      this.most[key] = Math.max(this.most[key], row[key]);
    }
  }

  get report(): Record<string, number> {
    const n = Math.max(this.count, 1);
    return {
      docs: Math.round(this.sum.docs / n),
      mostDocs: this.most.docs,
      kb: Math.round(this.sum.bytes / n / 1024),
      mostKb: Math.round(this.most.bytes / 1024),
      queries: Math.round(this.sum.queries / n),
      mostQueries: this.most.queries,
      idsRows: Math.round(this.sum.ids / n),
    };
  }
}

export class LazyB {
  /** One shape: `size` characters typed, then `edits` versions an edit, each persisted. */
  static async run(kind: string, size: number, edits: number): Promise<Record<string, unknown>> {
    const shape = new Shape(kind, new Rng(0x5eed));
    while (shape.text.order.visible < size) shape.step();
    const deployment = new Deployment();
    const author = Writer.replica("reader");
    await deployment.run("secret", async (ctx: MutationCtx) => {
      await Secret.open(ctx.db);
    });
    let pages = 0;
    const persist = async (): Promise<void> => {
      const seq = shape.seq;
      await deployment.run("flush", async (ctx: MutationCtx) => {
        const store = new Store(ctx.db, FIELD, "", seq);
        const roots = shape.text.persist(store, new Hashes());
        await store.flush();
        pages += store.pages;
        const version = {
          roots: Bytes.buffer(encodeRoots(roots)),
          tracks: Tracks.encode({ overrides: shape.text.overrides, marks: shape.text.marks }),
        };
        await Tops.write(ctx.db, FIELD, seq, version, pages, false);
      });
    };
    await persist();
    const versions: number[] = [shape.seq];
    const reads = new Tally();
    const compiles = new Tally();
    const lookups = { early: 0, late: 0, sum: 0, count: 0 };
    let idsRows = 0;
    for (let edit = 1; edit <= edits; edit++) {
      shape.step();
      await persist();
      versions.push(shape.seq);
      // The floor trails the head by 50 versions, as a slow device's pin holds it.
      const floor = versions[Math.max(0, versions.length - 51)] as number;
      await deployment.run("collect", async (ctx: MutationCtx) => {
        await new Sweeps(ctx).collect(FIELD, floor, new Meter(ctx));
      });
      if (edit % 10 !== 0) continue;
      const base = versions[Math.max(0, versions.length - 1 - (edit % 40))] as number;
      const read = await deployment.run("B", async (ctx: MutationCtx) => {
        const opened = await Base.open(ctx.db);
        return await opened.read(FIELD, undefined, author.bytes, base, new Map());
      });
      reads.add(read.spent);
      const text = read.result.text ?? "";
      const at = shape.rng.below(text.length + 1);
      const written = `${text.slice(0, at)}x${text.slice(at)}`;
      const compiled = await deployment.run("compile", async (ctx: MutationCtx) => {
        await Compile.text(
          ctx.db,
          { field: FIELD, base: read.result, written },
          author,
          new Mint(author, 0),
        );
      });
      compiles.add(compiled.spent);
      // The head's ids, each looked up at a version trailing it.
      const runs = shape.text.order.runs();
      let most = 0;
      for (let sample = 0; sample < 20; sample++) {
        const run = runs[shape.rng.below(runs.length)];
        if (run === undefined) continue;
        const id = run.first.add(shape.rng.below(run.len));
        const looked = await deployment.run("lookup", async (ctx: MutationCtx) => {
          const ids = new Ids(ctx.db, FIELD, base);
          await ids.fetch(id);
          return ids.rows;
        });
        most = Math.max(most, looked.result);
        lookups.sum += looked.result;
        lookups.count += 1;
      }
      if (edit <= edits / 3) lookups.early = Math.max(lookups.early, most);
      if (edit > (2 * edits) / 3) lookups.late = Math.max(lookups.late, most);
      idsRows = deployment.tables.table("ids").docs.size;
    }
    return {
      kind,
      size,
      edits,
      chars: shape.text.order.visible,
      items: shape.text.order.total,
      runs: shape.text.order.runs().length,
      viewPages: pages,
      orderPages: deployment.tables.table("orderPages").docs.size,
      idsRows,
      read: reads.report,
      compile: compiles.report,
      lookup: {
        mean: +(lookups.sum / Math.max(lookups.count, 1)).toFixed(2),
        mostEarly: lookups.early,
        mostLate: lookups.late,
      },
    };
  }
}
