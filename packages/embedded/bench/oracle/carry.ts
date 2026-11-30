/**
 * `carry`: what one push call hands its records' replays of the held fields they do not name
 * (docs/spec/fields/log.yaml, Prepared; docs/spec/fields/merge.yaml, Reads), counted through
 * `server/heads.ts`'s `Heads` over the deployment's call path at 1 and 10 records and 1 and 10
 * fields of one row. Each field is an unstarted list whose row holds items without ids, so
 * `render(S)`, which stamps them, is never the row's value and every field is handed; record `k`
 * names field `k mod fields` with no ops. A run hands its records' rows whole to its first record
 * and to each later one the fields the records before it moved (`lean/Embedded/Reads.lean`,
 * `handed`); a record replayed alone is handed its own rows whole. `unnamed` counts the fields of
 * a row the call writes that its check does not read, which a record reading them reads as the row;
 * `calls` the function calls the call makes, its check, its log and their component reads.
 */
import type { Value } from "convex/values";

import { Lineage } from "../../src/component/sequenced/lineage";
import { digest } from "../../src/component/chunked/version";
import { EntropyStream, withEntropy } from "../../src/lib/entropy";
import { EmbeddedInvariantError } from "../../src/lib/error";
import { DocumentSize } from "../../src/lib/size";
import type { HeldCall, HeldField, Pushed } from "../../src/server/batch";
import type { Place } from "../../src/server/folds";
import { Heads } from "../../src/server/heads";
import { Deployment } from "./deployment";
import { type Doc, Versions } from "./store";

const TABLE = "notes";
const ROW = "notes:1";
const WRITER = "c1".repeat(16);
const ITEMS: Value = [
  { k: "t1", v: 0 },
  { k: "t2", v: 1 },
];
const CALL: HeldCall = { writer: WRITER, forget: [], members: [], whole: false };

interface Count {
  readonly entries: number;
  readonly bytes: number;
  /** The most entries one record was handed. */
  readonly most: number;
  readonly calls: number;
}

export interface Carried {
  readonly records: number;
  readonly fields: number;
  /** A run of every record. */
  readonly run: Count;
  /** Each record replayed alone. */
  readonly alone: Count;
  /** Fields of the row the call writes that its check does not read, and their head's bytes. */
  readonly unnamed: { readonly fields: number; readonly bytes: number };
}

export class Carry {
  constructor(
    private readonly records: number,
    private readonly fields: number,
  ) {}

  get #names(): string[] {
    return Array.from({ length: this.fields }, (_, at) => `f${at}`);
  }

  get #entries(): HeldField[] {
    return Array.from({ length: this.records }, (_, at) => {
      const name = `f${at % this.fields}`;
      return {
        table: TABLE,
        rowId: ROW,
        name,
        field: Lineage.ref(TABLE, ROW, name),
        counter: at + 1,
        rows: [],
        pair: { seed: digest(ITEMS) },
      };
    });
  }

  #outside(table: string): Doc | null | undefined {
    if (table !== TABLE) return undefined;
    return {
      _id: ROW,
      _creationTime: 0,
      ...Object.fromEntries(this.#names.map((name) => [name, ITEMS])),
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
      async () => ({
        records: this.records,
        fields: this.fields,
        run: await this.#pass(false),
        alone: await this.#pass(true),
        unnamed: await this.#unnamed(),
      }),
    );
  }

  #open(): { store: Versions; deployment: Deployment } {
    const store = new Versions((table) => this.#outside(table));
    const deployment = new Deployment(store, TABLE, this.#names, {
      kind: "list",
      item: { kind: "map", fields: [] },
    });
    return { store, deployment };
  }

  /** The fields the call's check reads, as `server/call.ts` derives them. */
  static #places(this: void, deployment: Deployment, held: readonly HeldField[]): Place[] {
    return Heads.places(
      deployment.installation.kinds,
      held.map(({ field, table, rowId, name }) => ({ field, table, rowId, name })),
      held.map(({ table, rowId }) => ({ table, rowId, lineage: rowId })),
    );
  }

  /** The call's records in one run, or each alone: what each is handed, and the call's calls. */
  async #pass(alone: boolean): Promise<Count> {
    const { store, deployment } = this.#open();
    return await store.write(async (ctx) => {
      const held = this.#entries;
      const heads: Heads = Reflect.construct(Heads, [
        deployment.ctx(ctx, store.now),
        deployment.installation,
        CALL,
        Carry.#places(deployment, held),
        held.map((entry) => [entry]),
      ]);
      let entries = 0;
      let bytes = 0;
      let most = 0;
      for (const [at, entry] of held.entries()) {
        const handed = await heads.reads(
          new Set([entry.field]),
          alone || at === 0,
          async () => undefined,
        );
        entries += handed.length;
        bytes += DocumentSize.value(handed);
        most = Math.max(most, handed.length);
        const pushed = Carry.#pushed(entry);
        if ((await heads.prepare(pushed, async () => undefined)).kind !== "ready")
          throw new EmbeddedInvariantError(`carry: record ${at + 1} refused`);
        await heads.judge(pushed, () => undefined);
      }
      await heads.log(() => false);
      return { entries, bytes, most, calls: deployment.calls };
    });
  }

  /** The row's fields the call's check does not read whose head is not the row. */
  async #unnamed(): Promise<Carried["unnamed"]> {
    const { store, deployment } = this.#open();
    return await store.write(async (ctx) => {
      const viewed = Carry.#places(deployment, this.#entries);
      const every: Heads = Reflect.construct(Heads, [
        deployment.ctx(ctx, store.now),
        deployment.installation,
        CALL,
        this.#names.map((name) => ({
          field: Lineage.ref(TABLE, ROW, name),
          table: TABLE,
          rowId: ROW,
          name,
        })),
        [],
      ]);
      const unread = (await every.reads(new Set(), true, async () => undefined)).filter(
        ({ name }) => !viewed.some((place) => place.name === name),
      );
      return { fields: unread.length, bytes: DocumentSize.value(unread) };
    });
  }
}
