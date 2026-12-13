/**
 * {@link Stated}: the index ranges and documents one `fields.view` of a record reads, at `n` and
 * `10n` records of history on its field, the component's own handlers (`fields.view`, `fields.fold`)
 * run over an in-memory store of its schema's indexes. Three devices take turns, each having seen
 * every row but the last `behind` records before it writes, a writer's counters `stride` apart as
 * its records' other fields take the rest, and a settle folds the log after every `every` records.
 */
import { Domain } from "../../src/lib/domain";
import { EmbeddedInvariantError } from "../../src/lib/error";
import { hashValue } from "../../src/lib/hash";
import { Row, type Op } from "../../src/sequence/fold/row";
import { Frontier } from "../../src/sequence/fold/frontier";
import { Id } from "../../src/sequence/id";
import { Writer } from "../../src/sequence/writer";
import type { Kind } from "../../src/sequence/schema";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { fold, view } from "../../src/component/fields";
import { Tail, type Tailed } from "../../src/component/sequenced/tail";
import { stamp, Author } from "../../src/component/sequenced/author";
import { Counted, Store } from "./store";
import type { Stated } from "../../../../docs/spec/fields/log.yaml";

const NOTHING = hashValue(Domain.PLAIN, null);

interface Shape {
  readonly name: string;
  readonly kind: Kind;
  readonly ops: (writer: Writer, counter: number, at: number, held: Id[]) => Op[];
}

const SHAPES: readonly Shape[] = [
  {
    name: "count",
    kind: { kind: "count" },
    ops: () => [{ path: [], form: { kind: "count", diff: 1 } }],
  },
  {
    name: "set",
    kind: { kind: "set" },
    ops: (_writer, _counter, at) => [
      {
        path: [],
        form: at % 3 === 2 ? { kind: "remove", value: at - 2 } : { kind: "add", value: at },
      },
    ],
  },
  {
    name: "map",
    kind: {
      kind: "map",
      fields: [
        ["a", { kind: "cell" }],
        ["b", { kind: "cell" }],
      ],
    },
    ops: (_writer, _counter, at) => [
      { path: [], form: { kind: "assign", key: at % 2 === 0 ? "a" : "b", value: at } },
    ],
  },
  {
    name: "list",
    kind: { kind: "list", item: { kind: "value" } },
    ops: (writer, counter, at, held) => {
      if (at % 3 === 2 && held.length > 0) {
        const gone = held.splice(0, 1);
        return [{ path: [], form: { kind: "retract", items: gone } }];
      }
      const first = new Id(writer, counter);
      const left = held.at(-1);
      held.push(first);
      return [
        {
          path: [],
          form: {
            kind: "place",
            parent: undefined,
            left,
            right: undefined,
            side: "right",
            first,
            values: [at],
          },
        },
      ];
    },
  },
];

const NESTED: Shape = {
  name: "nested",
  kind: {
    kind: "map",
    fields: [
      ["list", { kind: "list", item: { kind: "value" } }],
      ["cell", { kind: "cell" }],
    ],
  },
  ops: (writer, counter, at, held) => {
    if (at % 2 === 1) return [{ path: [{ key: "cell" }], form: { kind: "cell", value: at } }];
    const first = new Id(writer, counter);
    const left = held.at(-1);
    held.push(first);
    return [
      {
        path: [{ key: "list" }],
        form: {
          kind: "place",
          parent: undefined,
          left,
          right: undefined,
          side: "right",
          first,
          values: [at],
        },
      },
    ];
  },
};

const WRITERS = [0, 1, 2].map((at) => Writer.replica(`viewed writer ${at}`));
const OWNER = { table: "rows", rowId: "rows:1", name: "f" };

export class ViewCost {
  static readonly shapes = [...SHAPES, NESTED];

  static async run(
    shape: Shape,
    n: number,
    behind = 0,
    every = 1,
    stride = 1,
    last = 20,
  ): Promise<{ ranges: number; documents: number }> {
    const store = new Store();
    await store.run(async ({ db }) => {
      await db.insert("contracts", {
        wire: CURRENT_WIRE_CONTRACT_ID,
        status: { kind: "begun", epoch: "0".repeat(32), first: true },
      });
    });
    const field = `viewed ${shape.name}`;
    const counters = new Map<string, number>();
    const logged: (readonly [string, number])[] = [];
    const items: Id[] = [];
    const spent = { ranges: 0, documents: 0 };
    for (let at = 0; at < n; at++) {
      const writer = WRITERS[at % WRITERS.length];
      if (writer === undefined) throw new EmbeddedInvariantError("viewed: no writer");
      const counter = (counters.get(writer.hex) ?? 0) + stride;
      const frontier = new Frontier(
        WRITERS.flatMap((held) => {
          const seen =
            held.hex === writer.hex
              ? counter - stride
              : logged
                  .slice(0, Math.max(0, at - behind))
                  .reduce((high, [hex, at]) => (hex === held.hex ? Math.max(high, at) : high), 0);
          return seen === 0 ? [] : [[held, seen] as const];
        }),
      );
      counters.set(writer.hex, counter);
      logged.push([writer.hex, counter]);
      const ops = shape.ops(writer, counter, at, items);
      const authored = new Row(writer, counter, Number.MAX_SAFE_INTEGER, frontier, ops);
      store.counted = new Counted();
      const viewed: { readonly fields: readonly { readonly tail: Tailed }[] } = await store.run(
        async (ctx) =>
          Reflect.apply(Reflect.get(view, "_handler"), view, [
            ctx,
            {
              entered: false,
              fields: [
                {
                  field,
                  kind: shape.kind,
                  row: authored.encode().slice().buffer,
                },
              ],
            },
          ]),
      );
      if (at >= n - last) {
        spent.ranges += store.counted.ranges;
        spent.documents += store.counted.documents;
      }
      await store.run(async ({ db }, snapshot) => {
        const row = new Row(writer, counter, stamp(snapshot), frontier, ops);
        const tail = Tail.decode(viewed.fields[0]?.tail);
        const writing: Author = Reflect.construct(Author, [db, snapshot]);
        await writing.render(
          { field, kind: shape.kind, started: false, owner: OWNER },
          row,
          at + 1,
          tail,
        );
      });
      for (let more = (at + 1) % every === 0; more;) {
        const folded: { readonly more: boolean } = await store.run(async (ctx) =>
          Reflect.apply(Reflect.get(fold, "_handler"), fold, [
            ctx,
            {
              table: OWNER.table,
              rowId: OWNER.rowId,
              fields: [{ name: OWNER.name, kind: shape.kind, seen: NOTHING, held: { heads: [] } }],
            },
          ]),
        );
        more = folded.more;
      }
    }
    return { ranges: spent.ranges / last, documents: spent.documents / last };
  }
}
