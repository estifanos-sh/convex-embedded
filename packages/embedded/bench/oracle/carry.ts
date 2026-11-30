/**
 * `carry`: what one push call hands its records' replays of the held fields they do not name
 * (docs/spec/fields/log.yaml, Prepared; docs/spec/fields/merge.yaml, Reads), counted through
 * `server/heads.ts`'s `Heads` over the deployment's call path at 1 and 10 records and 1 and 10
 * fields of one row, and 10 records on 10 rows of one field each. Each field is an unstarted list whose row holds items without ids, so
 * `render(S)`, which stamps them, is never the row's value and every field is handed; record `k`
 * names field `k mod fields` of row `k mod rows` with no ops. A run hands its records' rows whole to its first record
 * and to each later one the fields the records before it moved (`lean/Embedded/Reads.lean`,
 * `handed`); a record replayed alone is handed its own rows whole. `unnamed` counts the fields of
 * a row the call writes that its check does not read, which a record reading them reads as the row;
 * `calls` the function calls the call makes, its check, its log and their component reads. `wide`
 * counts one record naming every field of one row, unstarted and started, in the store's index
 * ranges and point reads, its check, log and hold among them; `directions` what each hand-off
 * weighed for a record replayed alone hands against one run (`lean/Embedded/Reads.lean`,
 * `needed`, `startsTotal`): the product's, handed by need (docs/spec/fields/log.yaml, Reads).
 */
import type { Value } from "convex/values";

import { Meter } from "../../src/component/meter";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { Lineage } from "../../src/component/sequenced/lineage";
import { digest } from "../../src/component/chunked/version";
import { EntropyStream, withEntropy } from "../../src/lib/entropy";
import { EmbeddedInvariantError } from "../../src/lib/error";
import { DocumentSize } from "../../src/lib/size";
import type { HeldCall, HeldField, Pushed } from "../../src/server/batch";
import type { Place } from "../../src/server/folds";
import { Heads } from "../../src/server/heads";
import { Stands } from "../../src/server/stands";
import { Values } from "../../src/sequence/values";
import { Deployment } from "./deployment";
import { type Doc, type Read, Versions, type Write } from "./store";

const TABLE = "notes";
const WRITER = "c1".repeat(16);
const ITEMS: Value = [
  { k: "t1", v: 0 },
  { k: "t2", v: 1 },
];
const CALL: HeldCall = { writer: WRITER, forget: [], members: [], whole: false };
const NONE = { fields: 0, rows: 0 };

export interface Count {
  readonly entries: number;
  readonly bytes: number;
  /** The most entries one record was handed. */
  readonly most: number;
  readonly calls: number;
  /** The replays of records replayed again after a miss. */
  readonly again: number;
}

export interface Carried {
  readonly records: number;
  readonly fields: number;
  readonly rows: number;
  /** A run of every record. */
  readonly run: Count;
  /** Each record replayed alone. */
  readonly alone: Count;
  /** Fields of the rows the call writes that its check does not read, and their head's bytes. */
  readonly unnamed: { readonly fields: number; readonly bytes: number };
}

interface Spent {
  readonly ranges: number;
  readonly gets: number;
}

/** What a call's records are handed under each hand-off counted against the floor of one run
 * (`run`): each alone, handed by need, as before by need every field named before it on any row
 * (`whole`); its device's run reading only its own row (`alone`, also what handing only the rows a
 * record writes hands), or every row a record before it named (`every`); its device's run reading
 * none of them where its deployment's reads every one, each record missing them once and replayed
 * again handed them (`missed`); every record in runs that begin again every second record
 * (`restarts`). */
export interface Directions {
  readonly records: number;
  readonly fields: number;
  readonly rows: number;
  readonly run: Count;
  readonly whole: Count;
  readonly alone: Count;
  readonly every: Count;
  readonly missed: Count;
  readonly restarts: Count;
}

/** Two pushes of one row's held fields from writers of their own, each naming one field of its
 * own, both on one snapshot: each one's read and write sets, and the reads of each that the
 * other's writes land in had the other committed first, by table (Convex's OCC check). Plain
 * Convex's two writes of different fields of one row conflict on the row's document. */
export interface Siblings {
  readonly started: boolean;
  readonly first: { readonly reads: number; readonly writes: number };
  readonly second: { readonly reads: number; readonly writes: number };
  /** The second push's reads the first's writes land in, by table and index. */
  readonly after: ReadonlyMap<string, number>;
  /** The first push's reads the second's writes land in, by table and index. */
  readonly before: ReadonlyMap<string, number>;
}

/** How the rows a wide record names stand before it: holding no chunk (`unstarted`), started by a
 * call before it that named every field and held it (`started`), inserted by the record's own run
 * (`born`), so no chunk document of theirs exists, or inserted and deleted by it (`gone`); or
 * unstarted rows the push leaves alone (`deferred`), so it logs every field for its settle.
 * `bare` is `born` under the bench's prototype of `arch/bornbare.md` (lane wbornbare): the hold
 * writes its fold into the row alone, keeping no chunk document of a born field, and is handed the
 * row its run inserted instead of reading it. `reborn` and `rebare` count the first later write:
 * a call before the record inserted each row and held its field, as today (`reborn`) or bare
 * (`rebare`), so the record's call finds it started, or unstarted holding the render. */
export type Stand =
  | "unstarted"
  | "started"
  | "born"
  | "gone"
  | "deferred"
  | "bare"
  | "reborn"
  | "rebare";

/** The component's tables a held field's documents live in. */
const CHUNKED: ReadonlySet<string> = new Set([
  "chunkHeads",
  "chunkBodies",
  "chunkNames",
  "chunkMaps",
  "chunkRows",
  "chunkAdoptions",
]);

/** One record naming every held field of each of its rows: what the call spends on them by phase,
 * in index ranges and point reads, and what the meters reserve for them. */
export interface Wide {
  readonly fields: number;
  readonly rows: number;
  readonly stand: Stand;
  /** The call's check: the row reads and its view, on the push's snapshot, each field's `S`
   * opened. */
  readonly check: Spent;
  /** The check's `chunks/view`, of {@link check}. */
  readonly view: Spent;
  /** The record's admission and judge. */
  readonly admit: Spent;
  /** The call's `chunks/log`. */
  readonly log: Spent;
  /** The fold of every field in the call's write: its rows' reads and `chunks/hold`. */
  readonly hold: Spent;
  /** The documents the call wrote, by table, each counted once as Convex counts them. */
  readonly written: Readonly<Record<string, number>>;
  /** The jobs the call scheduled. */
  readonly scheduled: number;
  /** The index ranges `Meter.chunks` reserves for the record's held fields. */
  readonly reserved: number;
  /** The fields left unfolded after the call, logged for the settle or holding no control: none
   * where its hold folded every field; of `gone` rows, every one logged or holding a control,
   * none where the hold dropped them (docs/spec/fields/log.yaml, Born); of `deferred` rows, every
   * one not logged, none where the log wrote each; of `bare` rows, every one logged or keeping a
   * control. */
  readonly unfolded: number;
}

export class Carry {
  /** Rows a record inserts that its run has not inserted yet. */
  readonly #unborn = new Set<string>();

  constructor(
    private readonly records: number,
    private readonly fields: number,
    private readonly rows = 1,
  ) {}

  static #row(this: void, at: number): string {
    return `${TABLE}:${at + 1}`;
  }

  get #names(): string[] {
    return Array.from({ length: this.fields }, (_, at) => `f${at}`);
  }

  get #entries(): HeldField[] {
    return Array.from({ length: this.records }, (_, at) => {
      const name = `f${at % this.fields}`;
      const rowId = Carry.#row(at % this.rows);
      return {
        table: TABLE,
        rowId,
        name,
        field: Lineage.ref(TABLE, rowId, name),
        counter: at + 1,
        rows: [],
        pair: { seed: digest(ITEMS) },
      };
    });
  }

  #outside(table: string, id: string): Doc | null | undefined {
    if (table !== TABLE) return undefined;
    if (this.#unborn.has(id)) return null;
    return {
      _id: id,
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
      EntropyStream.seeded(`carry:${this.records}:${this.fields}:${this.rows}`),
      async () => ({
        records: this.records,
        fields: this.fields,
        rows: this.rows,
        run: await this.#pass(false),
        alone: await this.#pass(true),
        unnamed: await this.#unnamed(),
      }),
    );
  }

  #open(): { store: Versions; deployment: Deployment } {
    const store = new Versions((table, _, id) => this.#outside(table, id));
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

  /** The call's records in one run, or each alone handed by need, its device's run reading only
   * its own row: what each is handed, and the call's calls. */
  async #pass(alone: boolean): Promise<Count> {
    return await this.#count((at) => alone || at === 0, alone ? () => new Set() : undefined);
  }

  /** The rows of the call's records before `at` and its own, by `table\u0000rowId`. */
  static #before(this: void, at: number, rows: number): Set<string> {
    return new Set(
      Array.from({ length: at + 1 }, (_, k) => `${TABLE}\u0000${Carry.#row(k % rows)}`),
    );
  }

  /** What the call's records are handed where a run begins at each record `begins` names, a record
   * replayed alone handed by `need` the rows its device's run read; one whose deployment's run
   * reads the rows `reads` names besides misses those outside them and is replayed again handed
   * them. */
  async #count(
    begins: (at: number) => boolean,
    need?: (at: number) => ReadonlySet<string>,
    reads?: (at: number) => ReadonlySet<string>,
  ): Promise<Count> {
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
      let again = 0;
      for (const [at, entry] of held.entries()) {
        const own = new Set([`${TABLE}\u0000${entry.rowId}`]);
        const needed = need?.(at);
        const hand = async (rows: ReadonlySet<string> | undefined): Promise<void> => {
          const handed = await heads.reads(
            entry.counter,
            new Set([entry.field]),
            begins(at),
            own,
            async () => undefined,
            rows,
          );
          entries += handed.length;
          bytes += DocumentSize.value(handed);
          most = Math.max(most, handed.length);
        };
        await hand(needed);
        const missed = [...(reads?.(at) ?? [])].filter(
          (row) => !own.has(row) && needed?.has(row) !== true,
        );
        if (needed !== undefined && missed.length > 0) {
          heads.unrun();
          again += 1;
          await hand(new Set([...needed, ...missed]));
        }
        const pushed = Carry.#pushed(entry);
        if ((await heads.prepare(pushed, async () => undefined)).kind !== "ready")
          throw new EmbeddedInvariantError(`carry: record ${at + 1} refused`);
        await heads.judge(pushed, () => undefined);
      }
      await heads.log(() => false);
      return { entries, bytes, most, calls: deployment.calls, again };
    });
  }

  /** {@link Directions}: each record alone, handed by need where its handler reads only its own
   * row and where it reads every row a record before it wrote, and every record in runs that begin
   * again every second record (`lean/Embedded/Reads.lean`, `needed`, `startsTotal`). */
  async directions(): Promise<Directions> {
    const before = (at: number): Set<string> => Carry.#before(at, this.rows);
    return await withEntropy(
      1_700_000_000_000,
      EntropyStream.seeded(`carry:directions:${this.records}:${this.fields}:${this.rows}`),
      async () => ({
        records: this.records,
        fields: this.fields,
        rows: this.rows,
        run: await this.#pass(false),
        whole: await this.#count(() => true),
        alone: await this.#pass(true),
        every: await this.#count(() => true, before),
        missed: await this.#count(
          () => true,
          () => new Set(),
          before,
        ),
        restarts: await this.#count((at) => at % 2 === 0),
      }),
    );
  }

  /** {@link Wide}: one record naming every field of each row, counted in the store; where
   * `started`, a call before it named every field and held it, which started each; where `born`,
   * the record's run inserts each row after its check, its held fields left to the hold as the
   * replay's capture leaves them. */
  async wide(stand: Stand): Promise<Wide> {
    const { store, deployment } = this.#open();
    const rowIds = Array.from({ length: this.rows }, (_, at) => Carry.#row(at));
    const empty: Value = [];
    const born = stand === "born" || stand === "gone" || stand === "bare";
    const later = stand === "reborn" || stand === "rebare";
    const seed = digest(born || later ? empty : ITEMS);
    const fields = new Set(
      rowIds.flatMap((rowId) => this.#names.map((name) => Lineage.ref(TABLE, rowId, name))),
    );
    const bare = (on: boolean): void => {
      store.kept = on
        ? (table, doc) => !(CHUNKED.has(table) && fields.has(String(doc.field)))
        : undefined;
      store.handed = new Set(on ? rowIds : []);
    };
    const held = (counter: number): HeldField[] =>
      rowIds.flatMap((rowId) =>
        this.#names.map((name) => ({
          table: TABLE,
          rowId,
          name,
          field: Lineage.ref(TABLE, rowId, name),
          counter,
          rows: [],
          pair: { seed },
        })),
      );
    const spent = (): Spent => ({ ...store.counted });
    const less = (after: Spent, before: Spent): Spent => ({
      ranges: after.ranges - before.ranges,
      gets: after.gets - before.gets,
    });
    const call = async (
      counter: number,
    ): Promise<
      Omit<Wide, "fields" | "rows" | "stand" | "reserved" | "unfolded" | "written" | "scheduled">
    > =>
      await store.write(async (ctx) => {
        const entries = held(counter);
        const heads: Heads = Reflect.construct(Heads, [
          deployment.ctx(ctx, store.now),
          deployment.installation,
          CALL,
          Carry.#places(deployment, entries),
          [entries],
          new Set([...this.#unborn].map((rowId) => `${TABLE}\u0000${rowId}`)),
        ]);
        deployment.spent.clear();
        const began = spent();
        await heads.reads(
          counter,
          new Set(entries.map(({ field }) => field)),
          true,
          new Set(rowIds.map((rowId) => `${TABLE}\u0000${rowId}`)),
          async () => undefined,
        );
        const checked = spent();
        const pushed = {
          ...Carry.#pushed(entries[0] ?? Carry.#none()),
          counter,
          clock: counter,
          held: entries,
        };
        if ((await heads.prepare(pushed, async () => undefined)).kind !== "ready")
          throw new EmbeddedInvariantError("carry: a wide record refused");
        for (const rowId of this.#unborn) await ctx.db.insert(TABLE, { _id: rowId });
        if (stand === "gone") for (const rowId of this.#unborn) await ctx.db.delete(TABLE, rowId);
        else this.#unborn.clear();
        await heads.judge(pushed, () => undefined);
        const admitted = spent();
        await heads.log(() => stand !== "deferred");
        const logged = less(spent(), admitted);
        const none = { ranges: 0, gets: 0 };
        const log = deployment.spent.get("chunks:log") ?? none;
        return {
          check: less(checked, began),
          view: deployment.spent.get("chunks:view") ?? none,
          admit: less(admitted, checked),
          log,
          hold: less(logged, log),
        };
      });
    await store.write(async (ctx) => {
      await ctx.db.insert("contracts", {
        wire: CURRENT_WIRE_CONTRACT_ID,
        resetting: false,
        epoch: "carry",
        first: true,
      });
      await ctx.db.insert("keys", { secret: new Uint8Array(32).fill(7).buffer });
    });
    if (stand === "started") await call(1);
    if (later) {
      for (const rowId of rowIds) this.#unborn.add(rowId);
      bare(stand === "rebare");
      await call(1);
      bare(false);
    }
    if (born) for (const rowId of rowIds) this.#unborn.add(rowId);
    bare(stand === "bare");
    const jobs = deployment.jobs;
    const phases = await call(stand === "started" || later ? 2 : 1);
    bare(false);
    const written: Record<string, number> = {};
    for (const key of new Set(
      store.footprint.writes.map(({ table, id }) => `${table}\u0000${id}`),
    )) {
      const table = key.slice(0, key.indexOf("\u0000"));
      written[table] = (written[table] ?? 0) + 1;
    }
    return {
      fields: this.fields,
      rows: this.rows,
      stand,
      ...phases,
      written,
      scheduled: deployment.jobs - jobs,
      reserved:
        Meter.chunks(
          born ? NONE : { fields: this.fields * this.rows, rows: this.rows },
          born && stand !== "bare" ? { fields: this.fields * this.rows, rows: this.rows } : NONE,
          true,
        ).databaseQueries ?? 0,
      unfolded:
        stand === "gone" || stand === "bare"
          ? store.count("chunkRows") + store.count("chunkHeads")
          : stand === "deferred"
            ? this.fields * this.rows - store.count("chunkRows")
            : store.count("chunkRows") +
              Math.max(0, this.fields * this.rows - store.count("chunkHeads")),
    };
  }

  /** {@link Siblings}: where `started`, a call before them named both fields and held them. */
  async siblings(started: boolean): Promise<Siblings> {
    const { store, deployment } = this.#open();
    const rowId = Carry.#row(0);
    const held = (names: readonly string[], counter: number): HeldField[] =>
      names.map((name) => ({
        table: TABLE,
        rowId,
        name,
        field: Lineage.ref(TABLE, rowId, name),
        counter,
        rows: [],
        pair: { seed: digest(ITEMS) },
      }));
    const push = async (
      writer: string,
      names: readonly string[],
      counter: number,
    ): Promise<{ reads: readonly Read[]; writes: readonly Write[] }> => {
      await store.write(async (ctx) => {
        const entries = held(names, counter);
        const heads: Heads = Reflect.construct(Heads, [
          deployment.ctx(ctx, store.now),
          deployment.installation,
          { ...CALL, writer },
          Carry.#places(deployment, entries),
          [entries],
        ]);
        await heads.reads(
          counter,
          new Set(entries.map(({ field }) => field)),
          true,
          new Set([`${TABLE}\u0000${rowId}`]),
          async () => undefined,
        );
        const pushed = {
          ...Carry.#pushed(entries[0] ?? Carry.#none()),
          counter,
          clock: counter,
          held: entries,
        };
        if ((await heads.prepare(pushed, async () => undefined)).kind !== "ready")
          throw new EmbeddedInvariantError("carry: a sibling push refused");
        await heads.judge(pushed, () => undefined);
        await heads.log(() => true);
      });
      return store.footprint;
    };
    await store.write(async (ctx) => {
      await ctx.db.insert("contracts", {
        wire: CURRENT_WIRE_CONTRACT_ID,
        resetting: false,
        epoch: "carry",
        first: true,
      });
      await ctx.db.insert("keys", { secret: new Uint8Array(32).fill(7).buffer });
    });
    if (started) await push(WRITER, this.#names, 1);
    const at = store.now;
    const first = await push("a1".repeat(16), ["f0"], 1);
    store.drop(at);
    const second = await push("b1".repeat(16), ["f1"], 1);
    const tables = (reads: readonly Read[]): ReadonlyMap<string, number> => {
      const out = new Map<string, number>();
      for (const read of reads) {
        const at = `${read.table}.${"index" in read ? read.index : "get"}`;
        out.set(at, (out.get(at) ?? 0) + 1);
      }
      return out;
    };
    return {
      started,
      first: { reads: first.reads.length, writes: first.writes.length },
      second: { reads: second.reads.length, writes: second.writes.length },
      after: tables(store.overlap(second.reads, first.writes)),
      before: tables(store.overlap(first.reads, second.writes)),
    };
  }

  static #none(this: void): never {
    throw new EmbeddedInvariantError("carry: a wide record of no field");
  }

  /** The cross-row read: the call's second record, on its own row, reads the first record's field
   * of the first row as `S`, in one run and alone handed by need the first row its device's run
   * read (`need_cross`), not as the row holds it. */
  async cross(): Promise<{ readonly run: boolean; readonly alone: boolean }> {
    const head = await this.#head(Carry.#row(0), "f0");
    const read = async (alone: boolean): Promise<boolean> => {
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
        let stands = new Stands();
        let seen: Value | undefined;
        for (const [at, entry] of held.entries()) {
          const rows = new Set([`${TABLE}\u0000${entry.rowId}`]);
          const handed = await heads.reads(
            entry.counter,
            new Set([entry.field]),
            alone || at === 0,
            rows,
            async () => undefined,
            alone ? new Set([`${TABLE}\u0000${Carry.#row(0)}`]) : undefined,
          );
          if (alone) stands = new Stands(handed);
          else stands.add(handed);
          if (at === 1) seen = stands.get(TABLE, Carry.#row(0), rows).get("f0") ?? ITEMS;
          const pushed = Carry.#pushed(entry);
          if ((await heads.prepare(pushed, async () => undefined)).kind !== "ready")
            throw new EmbeddedInvariantError(`carry: record ${at + 1} refused`);
          await heads.judge(pushed, () => undefined);
        }
        return seen !== undefined && Values.equal(seen, head);
      });
    };
    return { run: await read(false), alone: await read(true) };
  }

  /** A run that ended before the records it prepared ran: its first record, run again, is handed
   * no field only a record after it named, as in one run it reads it from its row
   * (`lean/Embedded/Reads.lean`, `seen`). */
  async split(): Promise<boolean> {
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
      const first = held[0];
      if (first === undefined) throw new EmbeddedInvariantError("carry: a split of no records");
      for (const [at, entry] of held.entries()) {
        await heads.reads(
          entry.counter,
          new Set([entry.field]),
          at === 0,
          new Set([`${TABLE}\u0000${entry.rowId}`]),
          async () => undefined,
        );
        if ((await heads.prepare(Carry.#pushed(entry), async () => undefined)).kind !== "ready")
          throw new EmbeddedInvariantError(`carry: record ${at + 1} refused`);
      }
      heads.unrun();
      const handed = await heads.reads(
        first.counter,
        new Set([first.field]),
        true,
        new Set([`${TABLE}\u0000${first.rowId}`]),
        async () => undefined,
      );
      return handed.every(({ rowId }) => rowId === first.rowId);
    });
  }

  /** `name` of `rowId` as a record naming it reads it. */
  async #head(rowId: string, name: string): Promise<Value> {
    const { store, deployment } = this.#open();
    return await store.write(async (ctx) => {
      const heads: Heads = Reflect.construct(Heads, [
        deployment.ctx(ctx, store.now),
        deployment.installation,
        CALL,
        [{ field: Lineage.ref(TABLE, rowId, name), table: TABLE, rowId, name }],
        [],
      ]);
      const rows = new Set([`${TABLE}\u0000${rowId}`]);
      const stood = await heads.reads(
        Number.MAX_SAFE_INTEGER,
        new Set(),
        true,
        rows,
        async () => undefined,
      );
      return stood.find((entry) => entry.name === name)?.read ?? ITEMS;
    });
  }

  /** The written rows' fields the call's check does not read whose head is not the row. */
  async #unnamed(): Promise<Carried["unnamed"]> {
    const { store, deployment } = this.#open();
    return await store.write(async (ctx) => {
      const viewed = Carry.#places(deployment, this.#entries);
      const every: Heads = Reflect.construct(Heads, [
        deployment.ctx(ctx, store.now),
        deployment.installation,
        CALL,
        Array.from({ length: this.rows }, (_, at) => Carry.#row(at)).flatMap((rowId) =>
          this.#names.map((name) => ({
            field: Lineage.ref(TABLE, rowId, name),
            table: TABLE,
            rowId,
            name,
          })),
        ),
        [],
      ]);
      const rows = new Set(
        Array.from({ length: this.rows }, (_, at) => `${TABLE}\u0000${Carry.#row(at)}`),
      );
      const unread = (
        await every.reads(Number.MAX_SAFE_INTEGER, new Set(), true, rows, async () => undefined)
      ).filter(
        ({ rowId, name }) => !viewed.some((place) => place.rowId === rowId && place.name === name),
      );
      return { fields: unread.length, bytes: DocumentSize.value(unread) };
    });
  }
}
