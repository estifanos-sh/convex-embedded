/**
 * `carry`: what one push call hands its records' replays of the held fields they do not name
 * (docs/spec/fields/log.yaml, Prepared; docs/spec/fields/merge.yaml, Reads), counted through
 * `server/heads.ts`'s `Heads` over the deployment's call path at 1 and 10 records and 1 and 10
 * fields. Each field is an unstarted list whose row holds items without ids, so `render(S)`, which
 * stamps them, is never the row's value and every field is handed; record `k` names field
 * `k mod fields` with no ops. A run hands the table whole to its first record and to each later
 * one the fields the records before it moved (`lean/Embedded/Reads.lean`, `handed`); beside it,
 * what the rule it replaced handed (each field a record before moved, to every later record), and
 * what a run of one record each, a record replayed alone, hands. A field no record names is in no
 * table the call hands, so a record reading it reads the row: `unnamed` counts those whose head on
 * the push's snapshot is not the row. `lazy` is what a read resolved on a replay's first touch of
 * the row would cost, predicted from these counts and not built: one component read in each replay
 * that reads a held field of the row it does not name (the writer's rows lie in the component's
 * tables; a read of a row hands the handler every field, so a row is what a read touches), and
 * still the entries of the fields the call's records before it moved, which no table holds before
 * the call logs them.
 */
import type { Value } from "convex/values";

import { digest } from "../../src/component/chunked/version";
import { EntropyStream, withEntropy } from "../../src/lib/entropy";
import { EmbeddedInvariantError } from "../../src/lib/error";
import { DocumentSize } from "../../src/lib/size";
import type { HeldCall, HeldField, Pushed } from "../../src/server/batch";
import { Heads } from "../../src/server/heads";
import { Stands } from "../../src/server/stands";
import { Deployment } from "./deployment";
import { type Doc, Versions } from "./store";

const TABLE = "notes";
const ROW = "notes:1";
const WRITER = "c1".repeat(16);
const ITEMS: Value = [
  { k: "t1", v: 0 },
  { k: "t2", v: 1 },
];

export interface Carried {
  readonly records: number;
  readonly fields: number;
  /** Entries a run of every record hands, and their bytes. */
  readonly entries: number;
  readonly bytes: number;
  /** What the replaced rule handed. */
  readonly stood: { readonly entries: number; readonly bytes: number };
  /** What a record replayed alone is handed, each record alone. */
  readonly alone: { readonly entries: number; readonly bytes: number };
  /** Fields no record names whose head is not the row, which every record reads as the row. */
  readonly unnamed: { readonly fields: number; readonly bytes: number };
  /** A lazy read with each record alone: component reads it adds, and entries it still hands. */
  readonly lazy: { readonly calls: number; readonly entries: number; readonly bytes: number };
}

export class Carry {
  constructor(
    private readonly records: number,
    private readonly fields: number,
  ) {}

  get #names(): string[] {
    return Array.from({ length: this.fields }, (_, at) => `f${at}`);
  }

  #outside(table: string): Doc | null | undefined {
    if (table !== TABLE) return undefined;
    return {
      _id: ROW,
      _creationTime: 0,
      ...Object.fromEntries(this.#names.map((name) => [name, ITEMS])),
    };
  }

  #held(counter: number): HeldField {
    const name = `f${(counter - 1) % this.fields}`;
    return {
      table: TABLE,
      rowId: ROW,
      name,
      field: `carry:${name}`,
      counter,
      rows: [],
      pair: { seed: digest(ITEMS) },
    };
  }

  static #pushed(this: void, held: HeldField): Pushed {
    return {
      functionName: "notes:edit",
      args: {},
      counter: held.counter,
      clock: held.counter,
      minted: 0,
      fields: [],
      held: [held],
      logicalFingerprint: "",
      mutationTime: 0,
      randomSeed: "",
      inserts: [],
      schedules: [],
      uploads: [],
      files: [],
      revisionCheckpoints: [],
    };
  }

  async run(): Promise<Carried> {
    return await withEntropy(
      1_700_000_000_000,
      EntropyStream.seeded(`carry:${this.records}:${this.fields}`),
      async () => await this.#run(),
    );
  }

  async #run(): Promise<Carried> {
    const store = new Versions((table) => this.#outside(table));
    const deployment = new Deployment(store, TABLE, this.#names, {
      kind: "list",
      item: { kind: "map", fields: [] },
    });
    return await store.write(async (ctx) => {
      const call: HeldCall = { writer: WRITER, forget: [], members: [], whole: false };
      const held = Array.from({ length: this.records }, (_, at) => this.#held(at + 1));
      const places = this.#names.map((name) => ({
        field: `carry:${name}`,
        table: TABLE,
        rowId: ROW,
        name,
      }));
      const named = Math.min(this.fields, this.records);
      const heads: Heads = Reflect.construct(Heads, [
        deployment.ctx(ctx, store.now),
        deployment.installation,
        call,
        places.slice(0, named),
        held.map((entry) => [entry]),
      ]);
      const every: Heads = Reflect.construct(Heads, [
        deployment.ctx(ctx, store.now),
        deployment.installation,
        call,
        places,
        [],
      ]);
      const unnamed = (await every.reads(new Set(), true, async () => undefined)).filter(
        ({ name }) => !places.slice(0, named).some((place) => place.name === name),
      );
      const stands = new Stands();
      const moved = new Set<string>();
      const out = {
        entries: 0,
        bytes: 0,
        stood: { entries: 0, bytes: 0 },
        alone: { entries: 0, bytes: 0 },
        unnamed: { fields: unnamed.length, bytes: DocumentSize.value(unnamed) },
      };
      for (const [at, entry] of held.entries()) {
        const handed = await heads.reads(new Set([entry.field]), at === 0, async () => undefined);
        stands.add(handed);
        out.entries += handed.length;
        out.bytes += DocumentSize.value(handed);
        for (const [name, read] of stands.get(TABLE, ROW) ?? []) {
          if (name === entry.name) continue;
          const bytes = DocumentSize.value(read);
          out.alone.entries += 1;
          out.alone.bytes += bytes;
          if (!moved.has(name)) continue;
          out.stood.entries += 1;
          out.stood.bytes += bytes;
        }
        const pushed = Carry.#pushed(entry);
        if ((await heads.prepare(pushed, async () => undefined)).kind !== "ready")
          throw new EmbeddedInvariantError(`carry: record ${at + 1} refused`);
        await heads.judge(pushed, () => undefined);
        moved.add(entry.name);
      }
      return {
        records: this.records,
        fields: this.fields,
        ...out,
        lazy: { calls: this.fields > 1 ? this.records : 0, ...out.stood },
      };
    });
  }
}
