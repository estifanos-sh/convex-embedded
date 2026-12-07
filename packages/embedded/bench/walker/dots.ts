/**
 * {@link Deployed}, {@link Adopted}: deployment dots and ids minted twice, over the component's
 * handlers on the in-memory store, and what one adoption reads.
 */
import { ConvexError } from "convex/values";

import { Domain } from "../../src/lib/domain";
import { EmbeddedInvariantError } from "../../src/lib/error";
import { hashValue } from "../../src/lib/hash";
import { Writer } from "../../src/sequence/id";
import type { Kind } from "../../src/sequence/schema";
import { Frontier, Ops, Row } from "../../src/sequence/fold/row";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { compile, fold, hosted, view } from "../../src/component/fields";
import schema from "../../src/component/schema";
import { Bytes } from "../../src/component/sequenced/bytes";
import { Compile } from "../../src/component/sequenced/compile";
import { Field } from "../../src/component/sequenced/field";
import { Handed } from "../../src/component/sequenced/handed";
import { Tail, type Tailed } from "../../src/component/sequenced/tail";
import { Writing, type Step } from "../../src/component/sequenced/writing";
import { Store } from "./store";
import type { Adopted } from "../../../../docs/spec/fields/log.yaml";
import type { Deployed } from "../../../../docs/spec/fields/ids.yaml";

const KIND: Kind = { kind: "text" };
/** The row a view of a field no record wrote stands on: no ops, no frontier. */
const ROW = new Row(Writer.replica("dd".repeat(16)), 1, 0, new Frontier([]), [])
  .encode()
  .slice().buffer;
const OWNER = { table: "rows", rowId: "rows:1", name: "f" };

type Ctx = Parameters<Parameters<Store["run"]>[0]>[0];

interface Counts {
  readonly dots: number;
  readonly ids: number;
  readonly doubled: number;
  readonly needless: number;
  readonly refused: boolean;
  readonly documents: number;
  readonly ranges: number;
  readonly bytes: number;
}

interface Viewed {
  readonly tail: Tailed;
  readonly adopted?: Step;
  readonly differs?: boolean;
}

type Spent = Omit<Counts, "dots" | "ids" | "doubled" | "needless">;

const handle = async (handler: unknown, ctx: unknown, args: unknown): Promise<unknown> =>
  await Reflect.apply(Reflect.get(Object(handler), "_handler"), handler, [ctx, args]);

const digest = (value: string): string => hashValue(Domain.PLAIN, value);

export class DotReuse {
  readonly store = new Store();

  static async open(): Promise<DotReuse> {
    const probe = new DotReuse();
    await probe.store.run(async ({ db }) => {
      await db.insert("contracts", {
        wire: CURRENT_WIRE_CONTRACT_ID,
        resetting: false,
        epoch: "0".repeat(32),
        first: true,
      });
    });
    return probe;
  }

  async hosted(
    writes: readonly { field: string; head?: string; written: string; named?: string }[],
  ): Promise<boolean> {
    const before = new Map(
      Object.keys(schema.tables).map((name) => [
        name,
        structuredClone([...this.store.table(name)]),
      ]),
    );
    try {
      await this.store.run(async (ctx) => {
        const runQuery = async (_ref: unknown, args: unknown) => await handle(compile, ctx, args);
        return await handle(
          hosted,
          { ...ctx, runQuery },
          {
            writes: writes.map(({ field, head, written, named }) => ({
              field,
              owner: OWNER,
              kind: KIND,
              ...(head === undefined ? {} : { head, headDigest: digest(head) }),
              written,
              digest: named ?? digest(written),
            })),
            bump: [],
          },
        );
      });
      return true;
    } catch (error) {
      if (!(error instanceof ConvexError)) throw error;
      for (const [name, docs] of before) {
        const table = this.store.table(name);
        table.clear();
        for (const [id, doc] of docs) table.set(id, doc);
      }
      return false;
    }
  }

  async fold(seen: string): Promise<void> {
    for (let more = true; more;) {
      const folded = await this.store.run(async (ctx) =>
        handle(fold, ctx, {
          table: OWNER.table,
          rowId: OWNER.rowId,
          fields: [{ name: OWNER.name, kind: KIND, seen: digest(seen), held: { heads: [] } }],
        }),
      );
      more = Reflect.get(Object(folded), "more") === true;
    }
  }

  async #view(
    ctx: Ctx,
    field: string,
    held: string,
    entered: boolean,
    tail?: Tailed,
    named = digest(held),
  ): Promise<Viewed> {
    const answer: { readonly fields: readonly Viewed[] } = await Reflect.apply(
      Reflect.get(view, "_handler"),
      view,
      [
        ctx,
        {
          entered,
          fields: [
            {
              field,
              kind: KIND,
              row: ROW,
              holds: { digest: named, ...(entered ? { carried: { value: held } } : {}) },
              ...(tail === undefined ? {} : { tail }),
            },
          ],
        },
      ],
    );
    const [viewed] = answer.fields;
    if (viewed === undefined)
      throw new EmbeddedInvariantError("dots: fields.view answered no field");
    return viewed;
  }

  async stale(field: string, held: string): Promise<Tailed> {
    const { tail } = await this.store.run(async (ctx) => await this.#view(ctx, field, held, false));
    return tail;
  }

  async adopt(field: string, held: string, tail?: Tailed): Promise<Spent> {
    return await this.store.run(async (ctx, snapshot) => {
      const { documents, ranges, bytes } = this.store.counted;
      const handed = tail === undefined ? undefined : new Handed().merge(tail).wire;
      const { adopted } = await this.#view(ctx, field, held, true, handed);
      const writing: Writing = Reflect.construct(Writing, [ctx.db, snapshot]);
      if (adopted !== undefined)
        await writing.apply({ field, kind: KIND, started: false, owner: OWNER }, adopted);
      return {
        refused: false,
        documents: this.store.counted.documents - documents,
        ranges: this.store.counted.ranges - ranges,
        bytes: this.store.counted.bytes - bytes,
      };
    });
  }

  async needless(field: string, held: string, named: string, tail: Tailed): Promise<number> {
    return await this.store.run(async (ctx) => {
      const handed = new Handed().merge(tail).wire;
      const { adopted, differs } = await this.#view(ctx, field, held, true, handed, named);
      return adopted !== undefined || differs === true ? 1 : 0;
    });
  }

  counts(field: string, value: string): { dots: number; ids: number; doubled: number } {
    const dots = new Set<string>();
    const ids = new Set<string>();
    let reused = 0;
    let shared = 0;
    let inserted = 0;
    for (const doc of this.store.table("fieldLog").values()) {
      if (doc.field !== field || !(doc.row instanceof ArrayBuffer)) continue;
      const dot = `${String(doc.writer)}:${String(doc.counter)}`;
      if (dots.has(dot)) reused += 1;
      dots.add(dot);
      for (const op of Row.decode(Bytes.of(doc.row)).ops) {
        if (op.form.kind === "insert") inserted += Ops.minted(op);
        Ops.mints(op, (id) => {
          const key = `${id.writer.hex}:${id.clock}`;
          if (ids.has(key)) shared += 1;
          ids.add(key);
        });
      }
    }
    return { dots: reused, ids: shared, doubled: Math.max(0, inserted - value.length) };
  }

  async rendering(field: string, written: string): Promise<void> {
    await this.store.run(async (ctx, snapshot) => {
      const opened = DotReuse.#field(
        await Reflect.apply(Field.open, Field, [ctx.db, field, KIND, snapshot]),
      );
      const writing: Writing = Reflect.construct(Writing, [ctx.db, snapshot]);
      const row = await Compile.row(opened, "a", written, [Writer.replica(field), 1], 0);
      await writing.render({ field, kind: KIND, started: true, owner: OWNER }, row, 1, opened.tail);
    });
  }

  async passed(field: string, tail: Tailed): Promise<number> {
    return await this.store.run(async (ctx, snapshot) => {
      const opened = DotReuse.#field(
        await Reflect.apply(Field.open, Field, [ctx.db, field, KIND, snapshot]),
      );
      const writing: Writing = Reflect.construct(Writing, [ctx.db, snapshot]);
      const handed: unknown = await Reflect.apply(Writing.handed, Writing, [
        ctx.db,
        snapshot,
        [{ field, tail: new Handed().merge(tail).wire }],
      ]);
      const held: unknown = handed instanceof Map ? handed.get(field) : undefined;
      const row = await Compile.row(opened, "ab", "abc", [Writer.replica(field), 2], 0);
      const { passed } = await writing.render(
        { field, kind: KIND, started: true, owner: OWNER },
        row,
        2,
        held instanceof Tail ? held : new Tail(),
      );
      return passed ? 1 : 0;
    });
  }

  static async render(n: number): Promise<Counts> {
    const probe = await DotReuse.open();
    const spent: Spent[] = [];
    let passed = 0;
    for (let at = 0; at < n; at++) {
      const field = `render text ${at}`;
      await probe.hosted([{ field, written: "a" }]);
      await probe.fold("a");
      const tail = await probe.stale(field, "a");
      await probe.rendering(field, "ab");
      const { documents, ranges, bytes } = probe.store.counted;
      passed += await probe.passed(field, tail);
      spent.push({
        refused: false,
        documents: probe.store.counted.documents - documents,
        ranges: probe.store.counted.ranges - ranges,
        bytes: probe.store.counted.bytes - bytes,
      });
    }
    const counts = DotReuse.#sum(probe, "render text", "abc", spent);
    return { ...counts, doubled: counts.doubled + passed };
  }

  static async edit(lag: number): Promise<Spent> {
    const probe = await DotReuse.open();
    const field = "edit text";
    await probe.hosted([{ field, written: "a" }]);
    await probe.fold("a");
    let text = "a";
    for (let at = 0; at < lag; at++) {
      await probe.hosted([{ field, head: text, written: `${text}b` }]);
      text = `${text}b`;
    }
    const { documents, ranges, bytes } = probe.store.counted;
    await probe.hosted([{ field, head: text, written: `${text}c` }]);
    return {
      refused: false,
      documents: probe.store.counted.documents - documents,
      ranges: probe.store.counted.ranges - ranges,
      bytes: probe.store.counted.bytes - bytes,
    };
  }

  static async stale(n: number): Promise<Counts> {
    const probe = await DotReuse.open();
    const spent: Spent[] = [];
    for (let at = 0; at < n; at++) {
      const field = `stale text ${at}`;
      await probe.hosted([{ field, written: "a" }]);
      await probe.fold("a");
      const tail = await probe.stale(field, "ax");
      await probe.hosted([{ field, head: "a", written: "ax" }]);
      spent.push(await probe.adopt(field, "ax", tail));
    }
    return DotReuse.#sum(probe, "stale text", "ax", spent);
  }

  static async device(n: number): Promise<Counts> {
    const probe = await DotReuse.open();
    const spent: Spent[] = [];
    for (let at = 0; at < n; at++) {
      const field = `device text ${at}`;
      await probe.hosted([{ field, written: "a" }]);
      await probe.fold("a");
      const tail = await probe.stale(field, "ab");
      await probe.rendering(field, "ab");
      spent.push(await probe.adopt(field, "ab", tail));
    }
    return DotReuse.#sum(probe, "device text", "ab", spent);
  }

  static async twice(n: number): Promise<Counts> {
    const probe = await DotReuse.open();
    const spent: Spent[] = [];
    for (let at = 0; at < n; at++) {
      const field = `twice text ${at}`;
      await probe.hosted([{ field, written: "a" }]);
      await probe.fold("a");
      const { documents, ranges, bytes } = probe.store.counted;
      const stood = await probe.hosted([
        { field, head: "a", written: "ab" },
        { field, head: "a", written: "ac" },
      ]);
      spent.push({
        refused: !stood,
        documents: probe.store.counted.documents - documents,
        ranges: probe.store.counted.ranges - ranges,
        bytes: probe.store.counted.bytes - bytes,
      });
    }
    return DotReuse.#sum(probe, "twice text", "a", spent);
  }

  static async shown(n: number): Promise<Counts> {
    const probe = await DotReuse.open();
    const spent: Spent[] = [];
    let needless = 0;
    for (let at = 0; at < n; at++) {
      const field = `shown text ${at}`;
      const named = digest(`ab ${field}`);
      await probe.hosted([{ field, written: "a" }]);
      await probe.fold("a");
      await probe.hosted([{ field, head: "a", written: "ab" }]);
      const tail = await probe.stale(field, "ab");
      await probe.hosted([{ field, head: "ab", written: "ab", named }]);
      const { documents, ranges, bytes } = probe.store.counted;
      needless += await probe.needless(field, "ab", named, tail);
      spent.push({
        refused: false,
        documents: probe.store.counted.documents - documents,
        ranges: probe.store.counted.ranges - ranges,
        bytes: probe.store.counted.bytes - bytes,
      });
    }
    return { ...DotReuse.#sum(probe, "shown text", "ab", spent), needless };
  }

  static async plain(n: number): Promise<Counts> {
    const probe = await DotReuse.open();
    const spent: Spent[] = [];
    for (let at = 0; at < n; at++) {
      const field = `plain text ${at}`;
      await probe.hosted([{ field, written: "a" }]);
      await probe.fold("a");
      spent.push(await probe.adopt(field, "ay"));
    }
    return DotReuse.#sum(probe, "plain text", "ay", spent);
  }

  static #field(this: void, opened: unknown): Field {
    if (opened instanceof Field) return opened;
    throw new EmbeddedInvariantError("dots: Field.open answered no field");
  }

  static #sum(
    this: void,
    probe: DotReuse,
    name: string,
    value: string,
    spent: readonly Spent[],
  ): Counts {
    let [dots, ids, doubled, documents, ranges, bytes, refused] = [0, 0, 0, 0, 0, 0, true];
    for (let at = 0; at < spent.length; at++) {
      const counted = probe.counts(`${name} ${at}`, value);
      dots += counted.dots;
      ids += counted.ids;
      doubled += counted.doubled;
    }
    for (const one of spent) {
      documents += one.documents;
      ranges += one.ranges;
      bytes += one.bytes;
      refused &&= one.refused;
    }
    return { dots, ids, doubled, needless: 0, refused, documents, ranges, bytes };
  }

  static async lines(): Promise<{ lines: string[]; flat: boolean }> {
    const n = 1;
    const lines: string[] = [];
    let flat = true;
    for (const [name, run] of [
      ["stale", DotReuse.stale],
      ["device", DotReuse.device],
      ["render", DotReuse.render],
      ["twice", DotReuse.twice],
      ["shown", DotReuse.shown],
      ["plain", DotReuse.plain],
    ] as const) {
      const [small, large] = [await run(n), await run(10 * n)];
      const [at, atM] = [
        small.dots + small.ids + small.doubled + small.needless,
        large.dots + large.ids + large.doubled + large.needless,
      ];
      const pass = at === 0 && atM === 0;
      flat &&= pass;
      lines.push(
        `gate ${JSON.stringify({ item: "Deployed", gate: `deployment dots ${name} (TS)`, unit: "fieldLog rows sharing a dot, scalars sharing an id, scalars inserted past the row's value and views differing where a fresh one would not", n, m: 10 * n, at, atM, bound: "= 0", pass })}`,
      );
      lines.push(
        `note ${JSON.stringify({ item: "Deployed", case: name, refused: small.refused, perOperation: { documents: small.documents / n, ranges: small.ranges / n, bytes: small.bytes / n }, atM: { documents: large.documents / (10 * n), ranges: large.ranges / (10 * n), bytes: large.bytes / (10 * n) } })}`,
      );
    }
    const [quiet, lagged] = [await DotReuse.edit(0), await DotReuse.edit(10)];
    lines.push(
      `note ${JSON.stringify({ item: "Deployed", case: "hosted write past 0 and 10 unfolded hosted rows", at: quiet, atM: lagged })}`,
    );
    return { lines, flat };
  }
}
