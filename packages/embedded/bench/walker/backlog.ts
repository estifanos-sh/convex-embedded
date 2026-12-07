/**
 * {@link Shown}: the fold passes of a field whose log holds `b` and `10b` rows hosted writes flagged
 * rendered past its cursor, each pass a slice of {@link BacklogCost.SLICE} rows, over the
 * component's handlers on the in-memory store: the documents the first pass reads, and the
 * documents the whole drain reads a row it folds. A text's rows each append a char; a list's each
 * append an item and drop every seventh, so its passes fold from the list's seed ({@link Listed}).
 */
import { Domain } from "../../src/lib/domain";
import { hashValue } from "../../src/lib/hash";
import type { Kind } from "../../src/sequence/schema";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { compile, fold, hosted } from "../../src/component/fields";
import { EmbeddedInvariantError } from "../../src/lib/error";
import { Store } from "./store";
import type { Listed, Shown } from "../../../../docs/spec/fields/log.yaml";

type Written = string | number[];

interface Shape {
  readonly name: string;
  readonly kind: Kind;
  readonly item: string;
  readonly next: (at: number, held: Written | undefined) => Written;
}

const SHAPES: readonly Shape[] = [
  {
    name: "text",
    kind: { kind: "text" },
    item: "3d",
    next: (at, held) =>
      `${typeof held === "string" ? held : ""}${String.fromCharCode(97 + (at % 26))}`,
  },
  {
    name: "list",
    kind: { kind: "list", item: { kind: "value" } },
    item: "list drain",
    next: (at, held) => [...(Array.isArray(held) ? held.filter((_, i) => i % 7 !== 3) : []), at],
  },
];
const OWNER = { table: "rows", rowId: "rows:1", name: "f" };
const FIELD = "rows:1:f";

const handle = async (handler: unknown, ctx: unknown, args: unknown): Promise<unknown> =>
  await Reflect.apply(Reflect.get(Object(handler), "_handler"), handler, [ctx, args]);

const digest = (value: Written): string => hashValue(Domain.PLAIN, value);

interface Drained {
  readonly first: number;
  readonly total: number;
  readonly bytes: number;
  readonly tables: Map<string, number>;
  /** The documents the drain read by table. */
  readonly read: Map<string, number>;
  readonly passes: number;
}

export class BacklogCost {
  static readonly SLICE = 8;

  static async run({ kind, next }: Shape, rows: number): Promise<Drained> {
    const store = new Store();
    await store.run(async ({ db }) => {
      await db.insert("contracts", {
        wire: CURRENT_WIRE_CONTRACT_ID,
        resetting: false,
        epoch: "0".repeat(32),
        first: true,
      });
    });
    let held: Written | undefined;
    for (let at = 0; at < rows; at += 1) {
      const written = next(at, held);
      await store.run(async (ctx) => {
        const runQuery = async (_ref: unknown, args: unknown) => await handle(compile, ctx, args);
        await handle(
          hosted,
          { ...ctx, runQuery },
          {
            writes: [
              {
                field: FIELD,
                owner: OWNER,
                kind,
                ...(held === undefined ? {} : { head: held, headDigest: digest(held) }),
                written,
                digest: digest(written),
              },
            ],
            bump: [],
          },
        );
      });
      held = written;
    }
    const seen = digest(held ?? next(0, undefined));
    let first: number | undefined;
    let total = 0;
    let bytes = 0;
    const tables = new Map<string, number>();
    const read = new Map<string, number>();
    let passes = 0;
    for (let more = true; more;) {
      store.counted.documents = 0;
      store.counted.bytes = 0;
      store.counted.tables.clear();
      store.counted.read.clear();
      const folded = await store.run(async (ctx) =>
        handle(fold, ctx, {
          table: OWNER.table,
          rowId: OWNER.rowId,
          fields: [{ name: OWNER.name, kind, seen, held: { heads: [] } }],
          limit: BacklogCost.SLICE,
        }),
      );
      more = Reflect.get(Object(folded), "more") === true;
      first ??= store.counted.documents;
      total += store.counted.documents;
      bytes += store.counted.bytes;
      for (const [table, read] of store.counted.tables)
        tables.set(table, (tables.get(table) ?? 0) + read);
      for (const [table, docs] of store.counted.read)
        read.set(table, (read.get(table) ?? 0) + docs);
      passes += 1;
      if (passes > 4 * rows) throw new EmbeddedInvariantError("backlog: the drain never ends");
    }
    return { first: first ?? 0, total, bytes, tables, read, passes };
  }

  /** {@link Shown}, {@link Listed} */
  static async lines(): Promise<{ lines: string[]; flat: boolean }> {
    const b = 64;
    const lines: string[] = [];
    let flat = true;
    for (const shape of SHAPES) {
      const [small, large] = [
        await BacklogCost.run(shape, b),
        await BacklogCost.run(shape, 10 * b),
      ];
      const pass = large.first <= 2 * Math.max(small.first, 1);
      const [row, rowM] = [small.total / b, large.total / (10 * b)];
      const drain = rowM <= 2 * Math.max(row, 1);
      lines.push(
        `gate ${JSON.stringify({ item: shape.item, gate: `fold pass over a rendered ${shape.name} backlog (TS)`, unit: `documents the first fold pass of ${BacklogCost.SLICE} rows reads, the log holding n rendered rows past the cursor`, n: b, m: 10 * b, at: small.first, atM: large.first, ratio: large.first / Math.max(small.first, 1), bound: "<= 2x", pass })}`,
        `gate ${JSON.stringify({ item: shape.item, gate: `fold drain of a rendered ${shape.name} backlog (TS)`, unit: `documents the fold passes read a row they fold, ${BacklogCost.SLICE} rows a pass`, n: b, m: 10 * b, at: row, atM: rowM, ratio: rowM / Math.max(row, 1), passes: [small.passes, large.passes], bytes: [small.bytes / b, large.bytes / (10 * b)], tableBytes: Object.fromEntries([...large.tables].map(([table, read]) => [table, Math.round(read / (10 * b))])), tableDocuments: Object.fromEntries([...large.read].map(([table, docs]) => [table, [small.read.get(table) ?? 0, docs]])), bound: "<= 2x", pass: drain })}`,
      );
      flat &&= pass && drain;
    }
    return { lines, flat };
  }
}
