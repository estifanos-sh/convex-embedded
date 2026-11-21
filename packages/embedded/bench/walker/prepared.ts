/**
 * {@link Runs}: the records a push call's `prepare` reads and walks to find its runs, at `n` and
 * `10n` records of one module forced into runs of `k` by a counted model of the call's
 * transaction: `_settle:rows` answers the rows it is asked, `fields/walk` each record it is
 * handed, and the run transport answers its first `k` records, ending the run `rendered`. Counts
 * the rows read and the records walked for each record the call settles.
 */
import { componentsGeneric, getFunctionName } from "convex/server";
import { v } from "convex/values";

import { defineEmbeddedSchema, replicatedTable } from "../../src/schema";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/generated";
import { EmbeddedInvariantError } from "../../src/lib/error";
import { Limit } from "../../src/lib/limit";
import { TableNumber } from "../../src/lib/table";
import { Meter } from "../../src/component/meter";
import { Installation } from "../../src/server/installation";
import { Push } from "../../src/server/push";
import { Transport } from "../../src/server/transport";
import { Id, Writer } from "../../src/sequence/id";
import { Frontier, type Op, Row } from "../../src/sequence/fold/row";
import type { Batch, Ran, Replayed, RunRequest } from "../../src/server/batch";
import type { Runs } from "../../../../docs/spec/mutations/replay.yaml";

const NUMBER = 10_001;
const NAME = "notes:edit";
const REPLICA = "1".repeat(32);

interface Counts {
  rows: number;
  walked: number;
  runs: number;
  settled: number;
}

const nameOf = (reference: object): string => {
  const path: unknown = Reflect.get(reference, Symbol.for("toReferencePath"));
  return typeof path === "string" ? path : getFunctionName(reference as never);
};

class Model {
  readonly counts: Counts = { rows: 0, walked: 0, runs: 0, settled: 0 };

  constructor(private readonly short: number) {}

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
        rows: rows.map(({ id }) => ({ _id: id, _creationTime: 1, n: 0 })),
        at: 1n,
      };
    }
    if (name.endsWith("walk")) {
      const { records } = args as { records: { rows: unknown[] }[] };
      this.counts.walked += records.length;
      return { records: records.map(({ rows }) => rows.map(() => ({}))), read: {} };
    }
    throw new EmbeddedInvariantError(`prepared: a query ${name}`);
  }

  private mutation(name: string, args: unknown): Ran {
    if (name.endsWith("receipts/refuse"))
      throw new EmbeddedInvariantError(
        `prepared: a refusal ${JSON.stringify((args as { error: unknown }).error)}`,
      );
    if (!name.endsWith(`:${Transport.RUN}`))
      throw new EmbeddedInvariantError(`prepared: a mutation ${name}`);
    const run = (args as Record<string, RunRequest>)[Transport.FIELD];
    if (run === undefined) throw new EmbeddedInvariantError("prepared: a run without its request");
    const taken = Math.min(this.short, run.records.length);
    this.counts.runs += 1;
    this.counts.settled += taken;
    const answer: Replayed = {
      outcome: "merge",
      readyThrough: 0,
      rows: [],
      written: [],
      tails: [],
      woken: [],
      born: [],
      named: [],
      numbers: [],
      unmetered: Meter.UNREAD,
      contexts: 0,
    };
    return {
      answers: Array.from({ length: taken }, () => answer),
      contexts: 1,
      ...(taken < run.records.length ? { ended: { at: taken, why: "rendered" } } : {}),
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

  static async run(records: number, short: number): Promise<Counts> {
    const installation = new Installation({
      component: componentsGeneric().embedded as never,
      schema: defineEmbeddedSchema({ notes: replicatedTable({ n: v.number() }) }),
    });
    const writer = Writer.replica("prepared");
    const model = new Model(short);
    const batch: Batch = {
      kind: "batch",
      deployment: "d",
      epoch: 0 as never,
      replicaId: REPLICA,
      replicaRoot: REPLICA,
      runtime: {
        schemaHash: "",
        moduleGraphHash: "",
        contractId: CURRENT_WIRE_CONTRACT_ID,
      },
      acked: 0,
      records: Array.from({ length: records }, (_, at) => ({
        functionName: NAME,
        args: {},
        counter: at + 1,
        clock: at + 1,
        minted: 0,
        fields: [
          {
            table: "notes",
            rowId: TableNumber.encode(NUMBER, PreparedCost.bits(at)),
            field: "body",
            row: new Row(writer, at + 1, at + 1, new Frontier([[writer, at]]), [
              PreparedCost.op(writer, at),
            ])
              .encode()
              .slice().buffer,
          },
        ],
        logicalFingerprint: "",
        mutationTime: 0,
        randomSeed: "",
        inserts: [],
        schedules: [],
        uploads: [],
        files: [],
        revisionCheckpoints: [],
      })),
    };
    const push = new Push(installation);
    const handler: unknown = Reflect.get(push.mutation, "_handler");
    if (typeof handler !== "function")
      throw new EmbeddedInvariantError("prepared: a registered mutation without its handler");
    const answered = await Reflect.apply(handler, undefined, [model.ctx, { request: batch }]);
    if (process.env.PREPARED_DEBUG) console.log(JSON.stringify(answered).slice(0, 1500));
    if (model.counts.settled !== records)
      throw new EmbeddedInvariantError(`prepared: ${model.counts.settled} of ${records} settled`);
    return model.counts;
  }

  static async lines(): Promise<{ lines: string[]; flat: boolean }> {
    const k = 40;
    const n = 40;
    const [small, large] = [await PreparedCost.run(n, k), await PreparedCost.run(10 * n, k)];
    const lines: string[] = [];
    let flat = true;
    for (const [unit, at, atM] of [
      ["rows `_settle:rows` reads", small.rows, large.rows],
      ["records `fields/walk` walks", small.walked, large.walked],
    ] as const) {
      const [each, eachM] = [at / n, atM / (10 * n)];
      const pass = eachM <= 2 * Math.max(each, 1);
      flat &&= pass;
      lines.push(
        `gate ${JSON.stringify({ item: "S8", gate: "push prepare (TS)", unit: `${unit} a record settled, in runs of ${k}`, n, m: 10 * n, at: each, atM: eachM, ratio: eachM / Math.max(each, 1), runs: [small.runs, large.runs], bound: "<= 2x", pass })}`,
      );
    }
    return { lines, flat };
  }
}
