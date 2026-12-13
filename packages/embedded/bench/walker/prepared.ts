/**
 * {@link Runs}: the records a push call's `prepare` reads and walks to find its runs, at `n` and
 * `10n` records of one module forced into runs of `k` by a counted model of the call's
 * transaction: `_settle:rows` answers the rows it is asked, `fields/walk` each record it is
 * handed, and the run transport answers its first `k` records, ending the run by one of a run's
 * end kinds. Counts the rows read and the records walked for each record the call settles.
 *
 * {@link Walk}: the walk answers a record's cuts from what the record before it on its field left
 * (from what is shown, for the field's first), a typed text whose record `i` appends one char, and
 * the model's run bases each chained field as the run transport does ({@link Chain}). A record's
 * value is the one a fresh prepare at it would answer when it is every char its field's records
 * up to it typed, so a view kept past a run's end that bases a record on anything else differs.
 * The walk answers each field's first record a render and every later record of a text field one
 * as if the records before it rendered, as `fields/walk` does: a record handed the first kind on a
 * field its walk named before it would render over records that may have deferred.
 */
import { componentsGeneric, getFunctionName } from "convex/server";
import { v } from "convex/values";

import { defineEmbeddedSchema, replicatedTable } from "../../src/schema";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/generated";
import { EmbeddedInvariantError } from "../../src/lib/error";
import { Limit } from "../../src/lib/limit";
import { TableNumber } from "../../src/lib/table";
import { Meter } from "../../src/component/meter";
import type { Cut } from "../../src/component/sequenced/cut";
import { Computed } from "../../src/server/computed";
import { Installation } from "../../src/server/installation";
import { Chain } from "../../src/server/chain";
import { Push } from "../../src/server/push";
import { Transport } from "../../src/server/transport";
import { Id } from "../../src/sequence/id";
import { Writer } from "../../src/sequence/writer";
import { type Op, Row } from "../../src/sequence/fold/row";
import { Frontier } from "../../src/sequence/fold/frontier";
import {
  type Ran,
  type Replayed,
  type RunRequest,
  type SentBatch,
  ranValidator,
  runValidator,
} from "../../src/server/batch";
import { Crossed } from "../../src/server/crossed";
import type { Runs } from "../../../../docs/spec/mutations/replay.yaml";
import type { Walk } from "../../../../docs/spec/fields/log.yaml";

const NUMBER = 10_001;
const NAME = "notes:edit";
const REPLICA = "1".repeat(32);

type Why = "line" | "bytes" | "rendered" | "replaced";
/** `rows`: a row a record; `typed`: one row; `rendering`: one row, the second record of each run
 * rendering a row of its own, which its render writes and the run goes on past; `listed`: one
 * row whose field is not text, so no record is chained, the twentieth of each forty rendering,
 * writing no row
 * the call would then keep its later records from running on. */
type Layout = "rows" | "typed" | "rendering" | "listed";

interface Counts {
  rows: number;
  walked: number;
  runs: number;
  settled: number;
  differ: number;
  over: number;
}

const nameOf = (reference: object): string => {
  const path: unknown = Reflect.get(reference, Symbol.for("toReferencePath"));
  return typeof path === "string" ? path : getFunctionName(reference as never);
};

const char = (at: number): string => String.fromCharCode(97 + (at % 26));

const insert = (offset: number, after: string): Cut => ({
  kind: "text",
  path: [],
  rich: false,
  offset,
  unit: offset,
  before: "",
  after,
  removed: 0,
});

class Model {
  readonly counts: Counts = {
    rows: 0,
    walked: 0,
    runs: 0,
    settled: 0,
    differ: 0,
    over: 0,
  };
  readonly #first = new Map<number, boolean>();

  constructor(
    private readonly short: number,
    private readonly why: Why,
    private readonly row: (at: number) => number,
    private readonly layout: Layout,
  ) {}

  /** The chars every record of `at`'s row before it typed. */
  typed(at: number): string {
    let out = "";
    for (let before = 0; before < at; before += 1)
      if (this.row(before) === this.row(at)) out += char(before);
    return out;
  }

  get ctx(): object {
    const metrics = async () =>
      Object.fromEntries(
        Limit.METRICS.map((metric) => {
          const used = metric === "documentsRead" ? this.counts.rows + this.counts.walked : 0;
          return [metric, { used, remaining: Limit.OF[metric] - used }];
        }),
      );
    return {
      auth: { getUserIdentity: async () => null },
      db: {
        normalizeId: (_: string, id: string) => id,
        system: { normalizeId: () => null },
      },
      meta: {
        getTransactionMetrics: metrics,
        getRequestMetadata: async () => ({ requestId: "prepared" }),
        getSnapshotTs: () => 1n,
      },
      runQuery: async (reference: object, args: unknown) => this.query(nameOf(reference), args),
      runMutation: async (reference: object, args: unknown) =>
        this.mutation(nameOf(reference), args),
    };
  }

  private query(name: string, args: unknown): unknown {
    if (name.endsWith(":rows")) {
      const { rows } = args as { rows: { table: string; id: string }[] };
      this.counts.rows += rows.length;
      return {
        rows: rows.map(({ id }) => ({ _id: id, _creationTime: 1, n: 0, body: "" })),
        at: 1n,
      };
    }
    if (name.endsWith("walk")) {
      const { records } = args as { records: { seq: number; counter: number; rows: unknown[] }[] };
      this.counts.walked += records.length;
      const walked = new Set<number>();
      return {
        records: records.map(({ seq, counter, rows }) => {
          const at = counter - 1;
          const first = !walked.has(this.row(at));
          walked.add(this.row(at));
          this.#first.set(seq, first);
          const typed = this.typed(at);
          return rows.map(() => ({
            step: first && typed.length > 0 ? [insert(0, typed)] : [],
            own: [insert(typed.length, char(at))],
            chained: this.layout !== "listed",
            ...(first ? { rendered: [] } : this.layout === "listed" ? {} : { again: [] }),
          }));
        }),
        read: {},
      };
    }
    throw new EmbeddedInvariantError(`prepared: a query ${name}`);
  }

  private mutation(name: string, args: unknown): unknown {
    if (name.endsWith("fields/admit")) return { bound: true, answers: [], admission: null };
    if (name.endsWith("/refuse"))
      throw new EmbeddedInvariantError(
        `prepared: a refusal ${JSON.stringify((args as { error: unknown }).error)}`,
      );
    if (!name.endsWith(`:${Transport.RUN}`))
      throw new EmbeddedInvariantError(`prepared: a mutation ${name}`);
    const crossed: unknown = Reflect.get(Object(args), Transport.FIELD);
    if (crossed === undefined)
      throw new EmbeddedInvariantError("prepared: a run without its request");
    return Crossed.encode(ranValidator(), this.#run(Crossed.decode(runValidator(), crossed)));
  }

  #run(run: RunRequest): Ran {
    let taken = Math.min(this.short, run.records.length);
    let why: Why = this.why;
    this.counts.runs += 1;
    for (const { seq, seen = [] } of run.records)
      if (this.#first.get(seq) !== true && seen.some(({ view }) => "rendered" in view))
        this.counts.over += 1;
    const read = new Map(run.rows.map((held) => [`${held.table}\u0000${held.rowId}`, held]));
    const chain = new Chain(run.chain);
    const answers: Replayed[] = [];
    for (const [k, record] of run.records.slice(0, taken).entries()) {
      const at = record.pushed.counter - 1;
      const from = chain.bases(
        record,
        record.pushed.fields.map((field) => ({
          ...field,
          row: read.get(`${field.table}\u0000${field.rowId}`)?.row,
        })),
      );
      try {
        chain.step(record, from);
      } catch {
        this.counts.differ += 1;
        continue;
      }
      if (this.layout !== "listed")
        for (const { field } of record.seen ?? [])
          if (chain.left(field) !== this.typed(at) + char(at)) this.counts.differ += 1;
      const rendering =
        (this.layout === "listed" && at % 40 === 19) ||
        (this.layout === "rendering" && this.row(at) !== 0);
      answers.push({
        outcome: "merge",
        readyThrough: 0,
        admission: null,
        rows: [],
        written:
          rendering && this.layout === "rendering"
            ? record.pushed.fields.map(({ table, rowId }) => ({ table, rowId }))
            : [],
        tails: [],
        woken: [],
        born: [],
        named: [],
        numbers: [],
        unmetered: Meter.UNREAD,
        contexts: 0,
      });
      const later = run.records.slice(k + 1, taken);
      if (
        rendering &&
        later.some(({ seen = [] }) =>
          seen.some(
            ({ field, view }) =>
              (record.seen ?? []).some((own) => own.field === field) && view.chained !== true,
          ),
        )
      ) {
        taken = k + 1;
        why = "rendered";
        break;
      }
    }
    this.counts.settled += answers.length;
    return {
      answers,
      contexts: 1,
      spent: {},
      ...(taken < run.records.length ? { ended: { at: taken, why } } : {}),
    };
  }
}

export class PreparedCost {
  static bits(at: number): Uint8Array {
    const out = new Uint8Array(16);
    new DataView(out.buffer).setUint32(0, at + 1);
    return out;
  }

  static op(writer: Writer, at: number): Op {
    const first = new Id(writer, at);
    return {
      path: [],
      form: { kind: "insert", left: undefined, right: undefined, side: "right", first, text: "a" },
    };
  }

  static layout(layout: Layout, short: number): (at: number) => number {
    if (layout === "rows") return (at) => at + 1;
    if (layout === "typed" || layout === "listed") return () => 0;
    return (at) => (at % short === 1 ? at + 1 : 0);
  }

  static async run(records: number, short: number, why: Why, layout: Layout): Promise<Counts> {
    const installation = new Installation({
      component: componentsGeneric().embedded as never,
      schema: new Computed(defineEmbeddedSchema({ notes: replicatedTable({ n: v.number() }) })),
    });
    const writer = Writer.replica("prepared");
    const row = PreparedCost.layout(layout, short);
    const model = new Model(short, why, row, layout);
    const batch: SentBatch = {
      kind: "batch",
      replicaId: REPLICA,
      contract: CURRENT_WIRE_CONTRACT_ID,
      acked: 0,
      records: Array.from({ length: records }, (_, at) => ({
        n: NAME,
        a: {},
        c: at + 1,
        k: at + 1,
        s: "",
        t: 0,
        p: new ArrayBuffer(8),
        w: [
          [
            {
              table: "notes",
              rowId: TableNumber.encode(NUMBER, PreparedCost.bits(row(at))),
              field: "body",
              row: new Row(writer, at + 1, at + 1, new Frontier([[writer, at]]), [
                PreparedCost.op(writer, at),
              ])
                .encode()
                .slice().buffer,
            },
          ],
        ],
      })),
    };
    const push = new Push(installation);
    const handler: unknown = Reflect.get(push.mutation, "_handler");
    if (typeof handler !== "function")
      throw new EmbeddedInvariantError("prepared: a registered mutation without its handler");
    await Reflect.apply(handler, undefined, [model.ctx, { request: batch }]);
    if (model.counts.settled !== records)
      throw new EmbeddedInvariantError(`prepared: ${model.counts.settled} of ${records} settled`);
    return model.counts;
  }

  static async lines(): Promise<{ lines: string[]; flat: boolean }> {
    const k = 40;
    const n = 40;
    const lines: string[] = [];
    let flat = true;
    for (const [layout, why] of [
      ["rows", "replaced"],
      ["typed", "line"],
    ] as const) {
      const [small, large] = [
        await PreparedCost.run(n, k, why, layout),
        await PreparedCost.run(10 * n, k, why, layout),
      ];
      for (const [unit, at, atM] of [
        ["rows `_settle:rows` reads", small.rows, large.rows],
        ["records `fields/walk` walks", small.walked, large.walked],
      ] as const) {
        const [each, eachM] = [at / n, atM / (10 * n)];
        const pass = eachM <= 2 * Math.max(each, 1);
        flat &&= pass;
        lines.push(
          `gate ${JSON.stringify({ item: "S8", gate: "push prepare (TS)", unit: `${unit} a record settled, in runs of ${k}, ${layout} ending ${why}`, n, m: 10 * n, at: each, atM: eachM, ratio: eachM / Math.max(each, 1), runs: [small.runs, large.runs], bound: "<= 2x", pass })}`,
        );
      }
    }
    for (const [why, layout] of [
      ["line", "typed"],
      ["bytes", "typed"],
      ["replaced", "typed"],
      ["replaced", "rendering"],
      ["rendered", "listed"],
    ] as const) {
      const [kept, whole] = [
        await PreparedCost.run(10 * n, k, why, layout),
        await PreparedCost.run(10 * n, 10 * n, why, layout),
      ];
      const pass = kept.differ === 0 && whole.differ === 0;
      flat &&= pass;
      lines.push(
        `gate ${JSON.stringify({ item: "S8", gate: "push prepare kept views (TS)", unit: `records whose value differs from a fresh prepare's, ${layout}, runs of ${k} ending ${why}`, n: 10 * n, m: 10 * n, at: kept.differ, atM: whole.differ, runs: [kept.runs, whole.runs], walked: kept.walked, bound: "0", pass })}`,
      );
      const under = kept.over === 0 && whole.over === 0;
      flat &&= under;
      lines.push(
        `gate ${JSON.stringify({ item: "S8", gate: "push prepare kept views (TS)", unit: `records handed a first record's render on a field their walk named before them, ${layout}, runs of ${k} ending ${why}`, n: 10 * n, m: 10 * n, at: kept.over, atM: whole.over, runs: [kept.runs, whole.runs], walked: kept.walked, bound: "0", pass: under })}`,
      );
    }
    return { lines, flat };
  }
}
