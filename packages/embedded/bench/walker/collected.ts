/**
 * {@link Collected}: a collect pass (`Collect.step`) clearing a dropped row's fields of `d` and
 * `10d` documents over a counted model of Convex's indexes, whose deletes leave tombstones a later
 * range read walks past (convex-backend `INDEX_RETENTION_DELAY`). Counts the tombstones each step's
 * ranges walk before the first document they delete, and over the whole pass.
 */
import { Collect } from "../../src/component/sequenced/collect";
import type { Work } from "../../src/component/pass";
import { EmbeddedInvariantError } from "../../src/lib/error";
import { Limit } from "../../src/lib/limit";
import type { Collected } from "../../../../docs/spec/fields/log.yaml";

type Key = string | number | bigint;

interface Entry {
  readonly doc: Record<string, unknown> & { _id: string };
  gone: boolean;
}

const INDEXES: Record<string, readonly string[]> = {
  fieldLive: ["field"],
  fieldRendered: ["field"],
  fieldLog: ["field", "ts", "seq"],
  fieldLists: ["field", "slot", "ts", "seq"],
  fieldSeeded: ["field", "slot", "ts", "seq"],
  fieldSeeds: ["field"],
  fieldKeys: ["field", "slot", "key", "stamp", "writer", "counter", "index"],
  fieldReached: ["field", "slot", "writer"],
  fieldIds: ["field", "writer", "lo"],
  fieldMoves: ["field", "k"],
  fieldPages: ["field", "slot", "k"],
  fieldNodes: ["field"],
  fieldRoots: ["field"],
  fieldControl: ["field"],
  fieldClocks: ["field"],
  fieldFences: ["table", "rowId", "at"],
  rowControls: ["table", "rowId"],
};

const compare = (a: unknown, b: unknown): number => {
  const [x, y] = [a as Key, b as Key];
  return x < y ? -1 : x > y ? 1 : 0;
};

/** One table's one index: entries in key order, with tombstones kept where their rows were. */
class Table {
  readonly entries: Entry[] = [];
  #clock = 0;

  constructor(
    readonly name: string,
    readonly fields: readonly string[],
    private readonly model: Model,
  ) {}

  insert(doc: Record<string, unknown>): void {
    this.#clock += 1;
    const entry = { doc: { ...doc, _id: `${this.name}:${this.#clock}` }, gone: false };
    this.entries.push(entry);
    this.model.where.set(entry.doc._id, entry);
  }

  /** The documents whose index key stands in `constraints`, from the first of them, walking each tombstone it passes. */
  async *range(
    constraints: readonly { op: "eq" | "gt" | "gte"; field: string; value: Key }[],
  ): AsyncGenerator<Record<string, unknown> & { _id: string }> {
    const within = (entry: Entry): number => {
      for (const { op, field, value } of constraints) {
        const order = compare(entry.doc[field], value);
        if (op === "eq" && order !== 0) return order;
        if (op === "gt" && order <= 0) return -1;
        if (op === "gte" && order < 0) return -1;
      }
      return 0;
    };
    for (const entry of this.entries) {
      const at = within(entry);
      if (at < 0) continue;
      if (at > 0) return;
      if (entry.gone) {
        this.model.walked += 1;
        continue;
      }
      yield entry.doc;
    }
  }
}

class Model {
  readonly tables = new Map<string, Table>();
  readonly where = new Map<string, Entry>();
  walked = 0;

  constructor() {
    for (const [name, fields] of Object.entries(INDEXES))
      this.tables.set(name, new Table(name, fields, this));
  }

  table(name: string): Table {
    const held = this.tables.get(name);
    if (held === undefined) throw new EmbeddedInvariantError(`collected: no table ${name}`);
    return held;
  }

  get db(): object {
    return {
      query: (name: string) => ({
        withIndex: (_: string, range: (q: object) => unknown) => {
          const constraints: { op: "eq" | "gt" | "gte"; field: string; value: Key }[] = [];
          const q = {
            eq: (field: string, value: Key) => (constraints.push({ op: "eq", field, value }), q),
            gt: (field: string, value: Key) => (constraints.push({ op: "gt", field, value }), q),
            gte: (field: string, value: Key) => (constraints.push({ op: "gte", field, value }), q),
          };
          range(q);
          const docs = this.table(name).range(constraints);
          return Object.assign(docs, {
            first: async () => {
              for await (const doc of docs) return doc;
              return null;
            },
          });
        },
      }),
      delete: async (id: string) => {
        const entry = this.where.get(id);
        if (entry === undefined || entry.gone) throw new EmbeddedInvariantError(`collected: ${id}`);
        entry.gone = true;
      },
    };
  }
}

export class CollectCost {
  static async run(documents: number): Promise<{ steps: number; most: number; walked: number }> {
    const model = new Model();
    const fields = ["f", "g"];
    for (const field of fields) {
      for (let at = 0; at < documents; at += 1) {
        const ts = BigInt(at + 1);
        model.table("fieldLog").insert({ field, ts, seq: 0, writer: "w", counter: at, row: 1 });
        model.table("fieldIds").insert({ field, writer: "w", lo: at, hi: at, k: "k" });
        model
          .table("fieldPages")
          .insert({ field, slot: "s", k: `k${String(at).padStart(9, "0")}`, body: "" });
      }
      model.table("fieldControl").insert({ field });
    }
    const unspent = Object.fromEntries(
      Limit.METRICS.map((metric) => [metric, { used: 0, remaining: Limit.OF[metric] }]),
    );
    const collect = new Collect({
      db: model.db,
      meta: {
        getTransactionMetrics: async () => unspent,
        getSnapshotTs: () => BigInt(documents + 1),
      },
    } as never);
    let work: Work = { pass: "collect", rows: [{ table: "notes", rowId: "n", fields }] };
    let steps = 0;
    let most = 0;
    let walked = 0;
    for (;;) {
      model.walked = 0;
      const left = await collect.step(work);
      steps += 1;
      most = Math.max(most, model.walked);
      walked += model.walked;
      if (left === null) break;
      work = left;
      if (steps > 4 * documents) throw new EmbeddedInvariantError("collected: the pass never ends");
    }
    for (const table of model.tables.values())
      if (table.entries.some(({ gone }) => !gone))
        throw new EmbeddedInvariantError(`collected: ${table.name} holds a document`);
    return { steps, most, walked };
  }

  /** {@link Collected} */
  static async lines(): Promise<{ lines: string[]; flat: boolean }> {
    const d = 4_000;
    const [small, large] = [await CollectCost.run(d), await CollectCost.run(10 * d)];
    const pass = large.most <= 2 * Math.max(small.most, 1);
    return {
      lines: [
        `gate ${JSON.stringify({ item: "G2", gate: "collect step start (TS)", unit: "tombstones a collect step's ranges walk before its first delete, the most of any step", n: d, m: 10 * d, at: small.most, atM: large.most, ratio: large.most / Math.max(small.most, 1), steps: [small.steps, large.steps], walked: [small.walked, large.walked], bound: "<= 2x", pass })}`,
      ],
      flat: pass,
    };
  }
}
