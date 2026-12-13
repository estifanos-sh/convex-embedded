/**
 * {@link Root}, {@link Paged}: what each fold writes, at `n` and `10n` rows of a text and a rich
 * text typed by one and three writers at random lags and places, forward and backward, in bursts,
 * deleting and (rich) marking, over the component's own handlers (`fields.view`,
 * `Writing.render`, `fields.fold`) on the in-memory store: the documents and index entries a fold
 * writes (an insert or delete writes each of its table's indexes, its two system ones among them;
 * a patch or replace each index whose key it moves), the bytes of each document it inserts or
 * rewrites, and the root's bytes after it.
 */
import type { Value } from "convex/values";

import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { fold, view } from "../../src/component/fields";
import schema from "../../src/component/schema";
import { arrayBuffer } from "../../src/component/sequenced/bytes";
import { Tail, type Tailed } from "../../src/component/sequenced/tail";
import { View } from "../../src/component/sequenced/view";
import { stamp, Author } from "../../src/component/sequenced/author";
import { Domain } from "../../src/lib/domain";
import { EmbeddedInvariantError } from "../../src/lib/error";
import { hashValue } from "../../src/lib/hash";
import { DocumentSize } from "../../src/lib/size";
import { Fold } from "../../src/sequence/fold/field";
import { Row, opMinted } from "../../src/sequence/fold/row";
import { Writer } from "../../src/sequence/writer";
import type { Kind } from "../../src/sequence/schema";
import { Store } from "./store";
import type { Paged, Root } from "../../../../docs/spec/fields/log.yaml";

const NOTHING = hashValue(Domain.PLAIN, null);
const OWNER = { table: "rows", rowId: "rows:1", name: "f" };
const FIELD = "sown";
const VALUES: (Value | null)[] = [null, true, "red", "blue"];

type Doc = Record<string, unknown> & { _id: string };

const broken = (what: string): never => {
  throw new EmbeddedInvariantError(`sown: ${what}`);
};

class Draw {
  constructor(private seed: number) {}

  below(n: number): number {
    this.seed = (this.seed * 1103515245 + 12345) & 0x7fffffff;
    return Math.floor((this.seed / 0x80000000) * n);
  }

  chance(percent: number): boolean {
    return this.below(100) < percent;
  }
}

class Edited {
  constructor(
    readonly text: string[],
    readonly marks: (Map<string, Value> | undefined)[],
  ) {}

  static read(value: Value, rich: boolean): Edited {
    const held = rich && typeof value === "object" && value !== null ? value : undefined;
    const text = Reflect.get(held ?? {}, "text") ?? (rich ? "" : value);
    const scalars = Array.from(typeof text === "string" ? text : "");
    const doc = new Edited(
      scalars,
      scalars.map(() => undefined),
    );
    const marks = Reflect.get(held ?? {}, "marks");
    for (const mark of Array.isArray(marks) ? marks : []) {
      const [from, to, key, set] = ["from", "to", "key", "value"].map((name) =>
        Reflect.get(mark ?? {}, name),
      );
      if (typeof from !== "number" || typeof to !== "number" || typeof key !== "string") continue;
      for (let at = from; at < Math.min(to, doc.text.length); at++)
        (doc.marks[at] ??= new Map()).set(key, set ?? null);
    }
    return doc;
  }

  value(rich: boolean): Value {
    const text = this.text.join("");
    if (!rich) return text;
    const marks: Value[] = [];
    for (const key of ["b", "c"]) {
      let at = 0;
      while (at < this.text.length) {
        const held = this.marks[at]?.get(key);
        if (held === undefined) {
          at++;
          continue;
        }
        let past = at + 1;
        while (past < this.text.length && this.marks[past]?.get(key) === held) past++;
        marks.push({ from: at, key, to: past, value: held });
        at = past;
      }
    }
    return { marks, text };
  }

  insert(at: number, glyph: string, carried: boolean): void {
    const before = carried && at > 0 ? this.marks[at - 1] : undefined;
    const marks = before === undefined ? undefined : new Map(before);
    this.text.splice(at, 0, glyph);
    this.marks.splice(at, 0, marks);
  }

  paste(at: number, glyphs: readonly string[]): void {
    this.text.splice(at, 0, ...glyphs);
    this.marks.splice(at, 0, ...glyphs.map(() => undefined));
  }

  delete(at: number, len: number): void {
    this.text.splice(at, len);
    this.marks.splice(at, len);
  }

  mark(from: number, to: number, key: string, value: Value | null): void {
    for (let at = from; at < to && at < this.marks.length; at++)
      if (value === null) this.marks[at]?.delete(key);
      else (this.marks[at] ??= new Map()).set(key, value);
  }
}

interface Device {
  readonly writer: Writer;
  counter: number;
  clock: number;
  fold: Fold;
  delivered: number;
  cursor: number;
  back: boolean;
}

export class Written {
  documents = 0;
  entries = 0;
  bytes = 0;
  readonly tables = new Map<string, number>();

  add(table: string, documents: number, entries: number, bytes: number): void {
    this.documents += documents;
    this.entries += entries;
    this.bytes += bytes;
    this.tables.set(table, (this.tables.get(table) ?? 0) + documents);
  }
}

export interface Scene {
  readonly name: string;
  readonly writers: number;
  readonly rich: boolean;
  /** Glyphs pasted by the first row. */
  readonly paste: number;
  /** The share of the text, in percent, one row deletes at the middle of the run, or none. */
  readonly cut?: number;
  /** The share of rows, in percent, the deployment refuses. */
  readonly refuse?: number;
  /** One writer typing backward at its cursor and deleting there, a row a glyph. */
  readonly backspace?: true;
  /** One writer inserting a glyph at the head and deleting it again, a row each, the rest kept. */
  readonly churn?: true;
}

/** A field typed through the component, folded every few rows, its folds' writes counted. */
export class Keystrokes {
  readonly store = new Store();
  readonly kind: Kind;
  readonly devices: Device[];
  readonly draw: Draw;
  readonly log: { row: Row; refused: boolean }[] = [];
  folded = 0;
  next = 0;
  readonly folds: Written[] = [];
  readonly roots: number[] = [];
  readonly excepted: number[] = [];
  #counting: Written | undefined;

  constructor(readonly scene: Scene) {
    this.kind = { kind: scene.rich ? "rich" : "text" };
    this.draw = new Draw(scene.writers * 7919 + (scene.rich ? 1 : 0) + scene.paste);
    this.devices = Array.from({ length: scene.writers }, (_, at) => ({
      writer: Writer.replica(`sown ${scene.name} ${at}`),
      counter: 0,
      clock: 1,
      fold: new Fold(this.kind, Fold.TOP),
      delivered: 0,
      cursor: 0,
      back: false,
    }));
    this.#count();
  }

  #count(): void {
    const { db } = this.store;
    const { insert, patch, replace, delete: remove } = db;
    const indexes = (table: string): (readonly string[])[] => {
      const declared = Object.entries(schema.tables).find(([name]) => name === table)?.[1];
      return (declared?.[" indexes"]() ?? []).map(({ fields }) => fields);
    };
    const moved = (table: string, before: Doc | undefined, after: Doc | undefined): number =>
      indexes(table).filter((fields) =>
        fields.some((field) => !Object.is(before?.[field], after?.[field])),
      ).length;
    const counted = (table: string, entries: number, doc?: Doc) =>
      this.#counting?.add(table, 1, entries, doc === undefined ? 0 : DocumentSize.value(doc));
    db.insert = async (table, value) => {
      const id = await insert(table, value);
      counted(table, indexes(table).length + 2, this.store.table(table).get(id));
      return id;
    };
    db.delete = async (table, id) => {
      counted(table, indexes(table).length + 2);
      await remove(table, id);
    };
    db.patch = async (table, id, value) => {
      const before = this.store.table(table).get(id);
      const held = before === undefined ? undefined : { ...before };
      await patch(table, id, value);
      const after = this.store.table(table).get(id);
      counted(table, moved(table, held, after), after);
    };
    db.replace = async (table, id, value) => {
      const before = this.store.table(table).get(id);
      await replace(table, id, value);
      const after = this.store.table(table).get(id);
      counted(table, moved(table, before, after), after);
    };
  }

  static async open(scene: Scene): Promise<Keystrokes> {
    const typing = new Keystrokes(scene);
    await typing.store.run(async ({ db }) => {
      await db.insert("contracts", {
        wire: CURRENT_WIRE_CONTRACT_ID,
        status: { kind: "begun", epoch: "0".repeat(32), first: true },
      });
    });
    return typing;
  }

  /** `device` delivered every folded row and a drawn number of the rows past them. */
  #deliver(device: Device): void {
    const floor = Math.max(device.delivered, this.folded);
    const to = this.draw.chance(50)
      ? floor + this.draw.below(this.log.length - floor + 1)
      : this.log.length;
    for (const { row, refused } of this.log.slice(device.delivered, to)) {
      if (row.writer.hex === device.writer.hex) continue;
      if (refused) device.fold.spend(row.writer, row.counter);
      else device.fold.apply(row);
    }
    device.delivered = Math.max(device.delivered, to);
  }

  /** {@link Root}: one row written by a drawn device, logged as a rendering push logs it. */
  async write(at: number, rows: number, burst = 0): Promise<void> {
    const { draw, scene } = this;
    const device = this.devices[draw.below(this.devices.length)] ?? broken("no device");
    this.#deliver(device);
    const doc = Edited.read(device.fold.value(undefined), scene.rich);
    const len = doc.text.length;
    if (device.cursor > len || (scene.backspace !== true && draw.chance(15))) {
      device.cursor = draw.below(len + 1);
      device.back = draw.chance(30);
    }
    if (at === 0 && scene.paste > 0) {
      doc.paste(
        0,
        Array.from({ length: scene.paste }, () => this.#glyph()),
      );
      device.cursor = scene.paste;
    } else if (scene.churn === true) {
      if (at % 2 === 1) doc.insert(0, this.#glyph(), false);
      else doc.delete(0, 1);
    } else if (burst > 0) {
      const from = draw.below(len + 1);
      doc.paste(
        from,
        Array.from({ length: burst }, () => this.#glyph()),
      );
    } else if (scene.backspace === true) {
      if (device.cursor < len && draw.chance(45)) doc.delete(device.cursor, 1);
      else doc.insert(device.cursor, this.#glyph(), false);
    } else if (scene.cut !== undefined && at === Math.floor(rows / 2) && len > 4) {
      const gone = Math.floor((len * scene.cut) / 100);
      doc.delete(Math.floor((len - gone) / 2), gone);
      device.cursor = Math.floor((len - gone) / 2);
    } else {
      const roll = draw.below(100);
      if (roll < 40 || len < 4) {
        doc.insert(device.cursor, this.#glyph(), true);
        if (!device.back) device.cursor++;
      } else if (roll < 60) {
        for (let more = draw.below(6); more >= 0; more--)
          doc.insert(device.cursor++, this.#glyph(), false);
      } else if (roll < 80 || !scene.rich) {
        const from = draw.below(len);
        doc.delete(from, Math.min(len - from, 1 + draw.below(12)));
      } else {
        const from = draw.below(len);
        const to = Math.min(len, from + 1 + draw.below(20));
        doc.mark(from, to, draw.chance(50) ? "b" : "c", VALUES[draw.below(VALUES.length)] ?? null);
      }
      device.cursor = Math.min(device.cursor, doc.text.length);
    }
    const frontier = device.fold.frontier();
    device.counter += 1;
    const ops = device.fold.write(
      undefined,
      [device.writer, device.counter],
      [device.writer, device.clock],
      doc.value(scene.rich),
    );
    device.clock += ops.reduce((sum, op) => sum + opMinted(op), 0);
    const authored = new Row(device.writer, device.counter, Number.MAX_SAFE_INTEGER, frontier, ops);
    const viewed: { readonly fields: readonly { readonly tail: Tailed }[] } = await this.store.run(
      async (ctx) =>
        Reflect.apply(Reflect.get(view, "_handler"), view, [
          ctx,
          {
            entered: false,
            inserting: [],
            fields: [
              {
                field: FIELD,
                kind: this.kind,
                after: new View(frontier).bytes,
                row: arrayBuffer(authored.encode()),
              },
            ],
          },
        ]),
    );
    const refused = at > 0 && scene.refuse !== undefined && draw.chance(scene.refuse);
    const row = await this.store.run(async ({ db }, snapshot) => {
      const logged = new Row(device.writer, device.counter, stamp(snapshot), frontier, ops);
      const writing: Author = Reflect.construct(Author, [db, snapshot]);
      const named = { field: FIELD, kind: this.kind, started: false, owner: OWNER };
      const tail = Tail.decode(viewed.fields[0]?.tail);
      if (refused) await writing.refuse(named, logged, this.log.length + 1, true, tail);
      else await writing.render(named, logged, this.log.length + 1, tail);
      return logged;
    });
    if (refused) device.fold.refuse(device.writer, device.counter);
    else device.fold.settle(device.writer, device.counter, row.stamp);
    this.log.push({ row, refused });
  }

  #glyph(): string {
    const nth = this.next++ % 20_000;
    return String.fromCodePoint(0x4e00 + nth);
  }

  /** {@link Root}: the settle's fold calls until none has more, each one's writes counted. */
  async settle(): Promise<void> {
    for (let more = true; more;) {
      const written = new Written();
      this.#counting = written;
      const folded: { readonly more: boolean } = await this.store.run(async (ctx) =>
        Reflect.apply(Reflect.get(fold, "_handler"), fold, [
          ctx,
          {
            table: OWNER.table,
            rowId: OWNER.rowId,
            fields: [{ name: OWNER.name, kind: this.kind, seen: NOTHING, held: { heads: [] } }],
          },
        ]),
      );
      this.#counting = undefined;
      more = folded.more;
      if (written.documents === 0) continue;
      this.folds.push(written);
      const root = this.root ?? broken("no root");
      const { folded: _folded, ...rest } = root;
      this.roots.push(DocumentSize.value(root));
      this.excepted.push(DocumentSize.value(root) - DocumentSize.value(rest));
    }
    this.folded = this.log.length;
  }

  get root(): Doc | undefined {
    return [...this.store.table("fieldRoots").values()].find((doc) => doc.field === FIELD);
  }

  static async run(scene: Scene, rows: number, every: number): Promise<Keystrokes> {
    const typing = await Keystrokes.open(scene);
    for (let at = 0; at < rows; at++) {
      await typing.write(at, rows);
      if ((at + 1) % every === 0 || at === rows - 1) await typing.settle();
    }
    return typing;
  }
}

/** The gate lines {@link Keystrokes} counts, `n` and `10n` rows a scene. */
export class SownCost {
  static readonly SCENES: readonly Scene[] = [
    { name: "text 1", writers: 1, rich: false, paste: 2_000 },
    { name: "text 3", writers: 3, rich: false, paste: 40_000, cut: 60 },
    { name: "rich 1", writers: 1, rich: true, paste: 2_000 },
    { name: "rich 3", writers: 3, rich: true, paste: 40_000, cut: 60 },
    { name: "text 3 refused", writers: 3, rich: false, paste: 40_000, cut: 60, refuse: 5 },
  ];

  static async run(n: number): Promise<{ lines: string[]; flat: boolean }> {
    const lines: string[] = [];
    let flat = true;
    for (const scene of SownCost.SCENES) {
      const [small, large] = [
        await Keystrokes.run(scene, n, 4),
        await Keystrokes.run(scene, 10 * n, 4),
      ];
      for (const [at, typing] of [small, large].entries())
        lines.push(
          `sown ${JSON.stringify({
            scene: scene.name,
            rows: at === 0 ? n : 10 * n,
            folds: typing.folds.length,
            floored: typing.root?.floored !== undefined,
            documents: typing.folds.reduce((sum, { documents }) => sum + documents, 0),
            entries: typing.folds.reduce((sum, { entries }) => sum + entries, 0),
            bytes: typing.folds.reduce((sum, { bytes }) => sum + bytes, 0),
            root: { last: typing.roots.at(-1) ?? 0, most: Math.max(0, ...typing.roots) },
            folded: { last: typing.excepted.at(-1) ?? 0, most: Math.max(0, ...typing.excepted) },
            tables: Object.fromEntries(
              [
                ...typing.folds.reduce((all, { tables }) => {
                  for (const [table, count] of tables)
                    all.set(table, (all.get(table) ?? 0) + count);
                  return all;
                }, new Map<string, number>()),
              ].sort(([a], [b]) => (a < b ? -1 : 1)),
            ),
          })}`,
        );
      const per = (typing: Keystrokes, count: (written: Written) => number): number =>
        Math.round(
          typing.folds.reduce((sum, written) => sum + count(written), 0) /
            Math.max(typing.folds.length, 1),
        );
      for (const [name, unit, at, atM, bound] of [
        [
          "documents",
          "documents a fold writes",
          per(small, (w) => w.documents),
          per(large, (w) => w.documents),
          2,
        ],
        [
          "index entries",
          "index entries a fold writes",
          per(small, (w) => w.entries),
          per(large, (w) => w.entries),
          2,
        ],
        [
          "bytes",
          "bytes of the documents a fold writes",
          per(small, (w) => w.bytes),
          per(large, (w) => w.bytes),
          10,
        ],
        [
          "root bytes",
          "bytes of the root after the last fold",
          small.roots.at(-1) ?? 0,
          large.roots.at(-1) ?? 0,
          10,
        ],
      ] as const) {
        const pass = atM <= bound * Math.max(at, 1);
        flat &&= pass;
        lines.push(
          `gate ${JSON.stringify({ item: "S1", gate: `sown ${scene.name} ${name} (TS)`, unit, n, m: 10 * n, at, atM, bound: `<= ${bound}x`, pass })}`,
        );
      }
    }
    return { lines, flat };
  }
}
