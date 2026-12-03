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
import { ConvexError, convexToJson, type Value } from "convex/values";
import type { TransactionMetrics } from "convex/server";

import { Meter } from "../../src/component/meter";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { Answers } from "../../src/component/chunked/answer";
import { ConvexReads } from "../../src/component/chunked/reads";
import { Lineage } from "../../src/component/sequenced/lineage";
import { digest } from "../../src/component/chunked/version";
import { EntropyStream, withEntropy } from "../../src/lib/entropy";
import { EmbeddedInvariantError } from "../../src/lib/error";
import { DocumentSize } from "../../src/lib/size";
import { Limit, type Metric } from "../../src/lib/limit";
import { record as recordOf } from "../../src/lib/record";
import {
  decodeSent,
  encodeAnswer,
  Envelopes,
  type HeldCall,
  type HeldField,
  mutationTransportValidator,
  type Pushed,
  type RecordAnswer,
  type Replayed,
  type SentRecord,
  transportedValidator,
} from "../../src/server/batch";
import { Crossed } from "../../src/server/crossed";
import { Inserts } from "../../src/server/inserts";
import { Paged } from "../../src/server/paged";
import { Minted } from "../../src/lib/minted";
import { Judged } from "../../src/component/sequenced/judged";
import { Taken } from "../../src/component/sequenced/taken";
import { Receipts } from "../../src/component/sequenced/receipts";
import { Rows } from "../../src/component/sequenced/dropped";
import type { Bare, Receipt } from "../../src/component/sequenced/answers";
import { LIMITS } from "../../src/lib/limits";
import type { Place } from "../../src/server/folds";
import { Heads } from "../../src/server/heads";
import { memberKey } from "../../src/server/capture";
import { Missed } from "../../src/server/missed";
import { Packed } from "../../src/server/packed";
import { Stands } from "../../src/server/stands";
import type { Kind } from "../../src/sequence/schema";
import { Values } from "../../src/sequence/values";
import { Fold } from "../../src/sequence/chunk/fold";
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
/** A held field's kind and the items without ids its rows hold, which `render(S)` stamps. */
export interface Shape {
  readonly kind: Kind;
  readonly items: Value;
}

/** A list of maps declaring no nested container: one container. */
const LIST: Shape = { kind: { kind: "list", item: { kind: "map", fields: [] } }, items: ITEMS };

/** {@link ITEMS} as a plain write fills a row with the `_id`s a read gave, under the indices of
 * three writers (docs/spec/fields/merge.yaml, Born). */
const NAMED: Value = [
  { _id: "d0.4", k: "t1", v: 0 },
  { _id: "d2.1", k: "t2", v: 1 },
];
/** {@link NAMED} with one `_id` under 2^31, an index the dictionary never gives. */
const MEMBER: Value = [
  { _id: "d0.4", k: "t1", v: 0 },
  { _id: "d2147483648.0", k: "t2", v: 1 },
];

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

/** The `chunks` subscriptions (`component/chunks.ts`) a device of one writer holds open, one per
 * held field of a row, beside the writer's one `markers` read, which carries its admission, and how
 * many of each one later push of that writer, naming one field, runs again (its writes land in
 * their read sets, as Convex's OCC check finds them). */
export interface Reruns {
  readonly open: number;
  readonly again: number;
  /** The writer's markers reads run again: one a push. */
  readonly writer: number;
  /** The index ranges and point reads one chunks answer takes, on average. */
  readonly read: number;
}

/** How the rows a wide record names stand before it: holding no chunk (`unstarted`), started by a
 * call before it that named every field and held it (`started`), inserted by the record's own run
 * (`born`), so the hold keeps no chunk document of theirs (docs/spec/fields/log.yaml, Born), or
 * inserted and deleted by it (`gone`); or unstarted rows the push leaves alone (`deferred`), so it
 * logs every field for its settle. `reborn` counts the first later write: a call before the record
 * inserted each row and held its field bare, so the record's call finds it unstarted holding the
 * render. `kept` and `member` count the first later write of a row a plain write filled with items
 * naming `_id`s, `kept` under indices the dictionary gives, which the start keeps, `member` one
 * under 2^31, where a device holds its session's members, which it refuses, the field held Raw
 * (docs/spec/fields/merge.yaml, Born). `replaced` is `born` where each record's handler writes
 * {@link ITEMS} rather than the record's render, which its judge replaces: the row holds what the
 * handler wrote, unpatched, and the push answers that value's digest. */
export type Stand =
  | "unstarted"
  | "started"
  | "born"
  | "gone"
  | "deferred"
  | "reborn"
  | "kept"
  | "member"
  | "replaced";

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
  /** The index ranges and point reads the call's transaction spent, as Convex charges them: the
   * check's reads on its stale snapshot charge none (docs/spec/runtime/meta.yaml, Stale). */
  readonly charged: number;
  /** The documents the call wrote, by table, each write counted once as Convex counts them. */
  readonly written: Readonly<Record<string, number>>;
  /** The writes of a chunk document the call had written already, each of which Convex counts
   * again: none where every document a fold writes is written once (docs/spec/fields/log.yaml,
   * Started). */
  readonly rewritten: number;
  /** The jobs the call scheduled. */
  readonly scheduled: number;
  /** The index ranges `Meter.chunks` reserves for the record's held fields. */
  readonly reserved: number;
  /** Convex's text for the limit the push's meter found its call short of, holding back the
   * record's settle and its fields' log and hold before it ran (`server/call.ts`, `#record`): the
   * record's call, or the one before it that started or bore its rows, refused it
   * `EMBEDDED_INADMISSIBLE` `limitExceeded` and ran nothing of it; none where every call ran. */
  readonly refused?: string;
  /** The documents the meters predict the call writes for the record's held fields
   * (`Meter.chunks`): the once term and each field's, a started one's writing no start, and its
   * containers' as the value its row holds takes them (`Meter.bodies`); none of rows the record
   * inserts, whose writes are its handler's. */
  readonly predicted: number;
  /** The fields left unfolded after the call, logged for the settle or holding no control: none
   * where its hold folded every field; of `born` and `gone` rows, every one logged or keeping a
   * control, none where the hold kept them bare or dropped them (docs/spec/fields/log.yaml, Born);
   * of `deferred` rows, every one not logged, none where the log wrote each. */
  readonly unfolded: number;
  /** Of `replaced` rows, the fields the push answered otherwise than unstarted on the digest of
   * what the handler wrote. Of `kept` rows, the fields whose start renders a value other than the row's, re-minting an
   * `_id`; of `member` rows, the fields not held Raw, none where the check refused the record
   * over the Raw field it started (docs/spec/fields/log.yaml, Raw); none elsewhere. */
  readonly moved: number;
  /** What the call held past Convex's 8,192 items an array or a document past its 1 MiB, which
   * fails it untyped there. */
  readonly past: ReadonlyMap<string, number>;
  /** Of `born`, `gone` and `replaced` rows, the record's receipt once the call's log kept its
   * verdicts and bare fields on it, its inserts' ids at the longest a hosted id takes: its
   * documents, the bytes of the largest, the most items an array of it holds, and the bytes of
   * the one document it took spelled as before this rotation, each insert's ordinal, table and id
   * and each verdict an object. */
  readonly receipt?: {
    readonly documents: number;
    readonly bytes: number;
    readonly most: number;
    readonly before: number;
    readonly verdicts: number;
    /** The bare fields it keeps, and whether they are each field the call answered unstarted, as
     * it answered it, which a resend of the record is answered again (docs/spec/sync/reclaim.yaml,
     * Resent). */
    readonly bare: number;
    readonly repeated: boolean;
  };
}

/** Of one record writing every row of a call, each inserted with a held field: the most items an
 * array of what crosses a function call holds, as the call before this rotation spelled it
 * (`flat`) and as it goes (`sent`), and whether each decodes to what was encoded. */
export interface Lists {
  readonly rows: number;
  /** The record as its device sends it, `i`, `h`. */
  readonly record: { readonly flat: number; readonly sent: number; readonly decoded: boolean };
  /** Its answer, `rows`, `held`, `effects.inserts`. */
  readonly answer: { readonly flat: number; readonly sent: number };
  /** Its replay's transport, `pushed`, `written`, `heads`. */
  readonly replay: { readonly flat: number; readonly sent: number; readonly decoded: boolean };
  /** Its replay's answer, `rows`, `written`, `effects.inserts`. */
  readonly replayed: { readonly flat: number; readonly sent: number; readonly decoded: boolean };
  /** The bytes of the record, the answer, the transport and its answer as they go. */
  readonly bytes: number;
  /** The lists of its `fields/push` that grow with its rows, as `server/replays.ts` spells them
   * (`effects.inserts`, `fence`, `bump`, the answer's `born` and `effects.inserts`),
   * and `fields/collect`'s, one bytes value. */
  readonly push: { readonly flat: number; readonly sent: number };
  /** One held field writing one row a container, as many as the call's rows, in a record as its
   * device sends it. */
  readonly entry: { readonly flat: number; readonly sent: number; readonly decoded: boolean };
}

/** A call of two records whose check reads the second's fields in its transaction as the first's
 * turn begins: the second's fields, how many of them the check viewed, whether the second ends
 * the call at its boundary, the index ranges the transaction spent through the check and through
 * the first record's log and hold, and what the check held back for the first record. */
export interface Unviewed {
  readonly rows: number;
  readonly viewed: number;
  readonly cut: boolean;
  readonly checked: number;
  readonly spent: number;
  readonly reserved: number;
}

/** One record writing the held fields of a call's rows past Convex's 16,000 documents written:
 * what the meter predicted, the typed refusal it threw before the record ran, and the mutations
 * the store committed, none where the refusal rolled the call back. */
export interface Crossing {
  readonly rows: number;
  readonly predicted: number;
  readonly refusal?: { readonly code: unknown; readonly refusal: unknown };
  readonly committed: number;
}

export class Carry {
  /** Rows a record inserts that its run has not inserted yet. */
  readonly #unborn = new Set<string>();

  /** `shape`: the held fields' kind and the items without ids each row holds. */
  constructor(
    private readonly records: number,
    private readonly fields: number,
    private readonly rows = 1,
    private readonly shape: Shape = LIST,
  ) {}

  static #at(
    this: void,
    { table, rowId, name }: Place,
  ): { table: string; rowId: string; name: string } {
    return { table, rowId, name };
  }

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
        pair: { seed: digest(this.shape.items) },
      };
    });
  }

  #outside(table: string, id: string): Doc | null | undefined {
    if (table !== TABLE) return undefined;
    if (this.#unborn.has(id)) return null;
    return {
      _id: id,
      _creationTime: 0,
      ...Object.fromEntries(this.#names.map((name) => [name, this.shape.items])),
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
      inserts: "",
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
    const deployment = new Deployment(store, TABLE, this.#names, this.shape.kind);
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

  /** `rows` as a call hands them to a record replayed alone and its replay reads them back:
   * `need.rows`, {@link Packed} (`server/call.ts`, `server/replays.ts`). */
  static #wired(this: void, rows: ReadonlySet<string>): Set<string> {
    const need = Packed.decode(Packed.encode([...rows].map(Carry.#keyed)));
    if (need === undefined) throw new EmbeddedInvariantError("carry: need.rows unpacked");
    return new Set(need.map(({ table, rowId }) => memberKey(table, rowId)));
  }

  /** `rows` as a replay that missed them throws them and its call reads them back
   * (`server/missed.ts`). */
  static #thrown(this: void, rows: readonly string[]): string[] {
    const missed = Missed.decode(Missed.encode(rows.map(Carry.#keyed), 0));
    if (missed === undefined) throw new EmbeddedInvariantError("carry: embeddedMissed unread");
    return missed.rows.map(({ table, rowId }) => memberKey(table, rowId));
  }

  static #keyed(this: void, key: string): { table: string; rowId: string } {
    const [table = "", rowId = ""] = key.split("\u0000");
    return { table, rowId };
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
            rows === undefined ? undefined : Carry.#wired(rows),
          );
          entries += handed.length;
          bytes += DocumentSize.value(handed);
          most = Math.max(most, handed.length);
        };
        await hand(needed);
        const missed = Carry.#thrown(
          [...(reads?.(at) ?? [])].filter((row) => !own.has(row) && needed?.has(row) !== true),
        );
        if (needed !== undefined && missed.length > 0) {
          heads.unrun();
          again += 1;
          await hand(new Set([...needed, ...missed]));
        }
        const pushed = Carry.#pushed(entry);
        if ((await heads.prepare(pushed, async () => undefined)).kind !== "ready")
          throw new EmbeddedInvariantError(`carry: record ${at + 1} refused`);
        await heads.judge(
          pushed,
          () => undefined,
          () => undefined,
        );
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
   * replay's capture leaves them; where `reborn`, a call before it did so; where `kept` or
   * `member`, a plain write before it inserted each row holding {@link NAMED} or
   * {@link MEMBER}. Every write counts, as Convex counts its 16,000. A call whose transaction cannot
   * hold back the record's settle and its fields' log and hold (`Meter.chunks`) before it runs is
   * refused as the push refuses its first record ({@link Wide.refused}). */
  /** `handler`: the record's handler patches each row it names, as an application's write of a held
   * field does, under the limits the push leaves it past what it holds back for the record's hold,
   * less the hold's read of each row, which the handler's patch reads first (`Meter.written`): a
   * handler that crosses them is refused `limitExceeded`, typed, before the hold runs. */
  async wide(stand: Stand, handler = false): Promise<Wide> {
    const { store, deployment } = this.#open();
    const rowIds = Array.from({ length: this.rows }, (_, at) => Carry.#row(at));
    const born = stand === "born" || stand === "gone" || stand === "replaced";
    const plain = stand === "kept" ? NAMED : stand === "member" ? MEMBER : undefined;
    const seed = digest(plain ?? (born || stand === "reborn" ? [] : this.shape.items));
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
    const fields = this.fields * this.rows;
    const reserved = Meter.chunks(
      born
        ? { ...NONE, bodies: 0, content: 0, bytes: 0, written: 0, started: { ...NONE, keyed: 0 } }
        : {
            fields,
            rows: this.rows,
            bodies: fields * Meter.bodies(this.shape.kind, plain ?? this.shape.items),
            content: fields * Meter.content(this.shape.kind, plain ?? this.shape.items),
            bytes: 0,
            written: 0,
            started:
              stand === "started"
                ? {
                    fields,
                    rows: this.rows,
                    keyed: Fold.content(this.shape.kind) === "keyed" ? fields : 0,
                  }
                : { ...NONE, keyed: 0 },
          },
      born ? { fields, rows: this.rows } : NONE,
      true,
    );
    const holding = Meter.plus(Meter.SETTLE, reserved);
    let short: string | undefined;
    let read = 0;
    let refused = false;
    let charged = 0;
    let answered: Bare[] = [];
    const call = async (
      counter: number,
    ): Promise<
      Omit<
        Wide,
        | "fields"
        | "rows"
        | "stand"
        | "reserved"
        | "unfolded"
        | "written"
        | "rewritten"
        | "predicted"
        | "scheduled"
        | "moved"
        | "past"
        | "receipt"
        | "charged"
      >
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
        const none = { ranges: 0, gets: 0 };
        const crossed = (["databaseQueries", "documentsWritten", "bytesWritten"] as const).find(
          (metric) => ctx.used[metric] + (holding[metric] ?? 0) > Limit.OF[metric],
        );
        if (crossed !== undefined) {
          short = Limit.text(crossed);
          return { check: none, view: none, admit: none, log: none, hold: none };
        }
        const began = spent();
        const charging = ctx.used.databaseQueries;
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
        const prepared = await heads.prepare(pushed, async () => undefined);
        if (prepared.kind !== "ready") {
          if (stand !== "member") throw new EmbeddedInvariantError("carry: a wide record refused");
          refused = true;
          const check = less(checked, began);
          return {
            check,
            view: deployment.spent.get("chunks:view") ?? none,
            admit: none,
            log: none,
            hold: none,
          };
        }
        read = prepared.held.filter((field) => field.read !== undefined).length;
        const patched = new Map(
          entries.map(({ table, rowId, field }) => [
            `${table}\u0000${rowId}`,
            heads.held(field)?.bytes ?? 0,
          ]),
        );
        let writing = 0;
        for (const size of patched.values()) writing += size;
        if (
          !born &&
          ctx.used.bytesWritten + (holding.bytesWritten ?? 0) + writing > LIMITS.bytesWritten
        ) {
          short = Limit.text("bytesWritten");
          return {
            check: less(checked, began),
            view: deployment.spent.get("chunks:view") ?? none,
            admit: none,
            log: none,
            hold: none,
          };
        }
        if (handler) {
          const cap =
            ctx.used.databaseQueries +
            LIMITS.indexRanges -
            charging -
            (holding.databaseQueries ?? 0) +
            (Meter.written({
              fields,
              rows: this.rows,
              started: stand === "started" ? { fields, rows: this.rows } : NONE,
            }).databaseQueries ?? 0);
          for (const rowId of rowIds) {
            await ctx.db.get(TABLE, rowId);
            await ctx.db.patch(TABLE, rowId, { touched: counter });
            if (ctx.used.databaseQueries <= cap) continue;
            short = Limit.text("databaseQueries");
            const check = less(checked, began);
            return {
              check,
              view: deployment.spent.get("chunks:view") ?? none,
              admit: none,
              log: none,
              hold: none,
            };
          }
        }
        const inserting = this.#unborn.size > 0;
        for (const rowId of this.#unborn)
          await ctx.db.insert(TABLE, {
            _id: rowId,
            ...(stand === "replaced"
              ? Object.fromEntries(this.#names.map((name) => [name, this.shape.items]))
              : {}),
          });
        if (stand === "gone") for (const rowId of this.#unborn) await ctx.db.delete(TABLE, rowId);
        else this.#unborn.clear();
        await heads.judge(
          pushed,
          (place) =>
            stand === "replaced" ? { ...Carry.#at(place), written: this.shape.items } : undefined,
          () => undefined,
        );
        // As a push's settle does, the record's receipt is filed before the call's log keeps its
        // verdicts and bare fields on it.
        if (inserting) {
          const receipts: Receipts = Reflect.construct(Receipts, [ctx.db, WRITER]);
          await receipts.file({
            counter,
            claim: "c".repeat(64),
            seed: new ArrayBuffer(32),
            outcome: "merge",
            effects: {
              inserts: Taken.encode(
                rowIds.map((id, ordinal) => ({ ordinal, id: Carry.#hosted(id) })),
              ),
              schedules: [],
              uploads: [],
              revisions: [],
            },
          });
          await receipts.close();
        }
        const admitted = spent();
        const landed = await heads.log(() => stand !== "deferred");
        answered = landed.flatMap(({ field, chunks }) =>
          chunks.kind === "unstarted"
            ? [
                {
                  field,
                  digest: chunks.row.digest,
                  ...(chunks.own === undefined ? {} : { own: chunks.own }),
                },
              ]
            : [],
        );
        if (stand === "replaced")
          read = landed.filter(
            ({ chunks }) =>
              chunks.kind !== "unstarted" || chunks.row.digest !== digest(this.shape.items),
          ).length;
        const logged = less(spent(), admitted);
        const log = deployment.spent.get("chunks:log") ?? none;
        charged = ctx.used.databaseQueries - charging;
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
    if (stand === "started") {
      store.unlimited = true;
      await call(1).finally(() => {
        store.unlimited = false;
      });
    }
    if (stand === "reborn") {
      for (const rowId of rowIds) this.#unborn.add(rowId);
      await call(1);
    }
    if (plain !== undefined)
      await store.write(async (ctx) => {
        for (const rowId of rowIds)
          await ctx.db.insert(TABLE, {
            _id: rowId,
            ...Object.fromEntries(this.#names.map((name) => [name, plain])),
          });
      });
    if (born) for (const rowId of rowIds) this.#unborn.add(rowId);
    const jobs = deployment.jobs;
    const phases = await call(stand === "started" || stand === "reborn" ? 2 : 1);
    if (short !== undefined)
      return {
        fields: this.fields,
        rows: this.rows,
        stand,
        ...phases,
        written: {},
        charged,
        rewritten: 0,
        scheduled: 0,
        reserved: reserved.databaseQueries ?? 0,
        predicted: born ? 0 : (reserved.documentsWritten ?? 0),
        unfolded: 0,
        moved: 0,
        past: new Map(),
        refused: short,
      };
    const written: Record<string, number> = {};
    const chunks = new Set<string>();
    let rewritten = 0;
    for (const { table, id } of store.footprint.writes) {
      written[table] = (written[table] ?? 0) + 1;
      if (!table.startsWith("chunk")) continue;
      if (chunks.has(`${table}\u0000${id}`)) rewritten += 1;
      chunks.add(`${table}\u0000${id}`);
    }
    const raw = store.docs("chunkHeads").filter((doc) => doc.raw === true).length;
    const receipt = born ? Carry.#receipt(store.docs("receipts"), answered) : undefined;
    return {
      ...(receipt === undefined ? {} : { receipt }),
      fields: this.fields,
      rows: this.rows,
      stand,
      ...phases,
      written,
      charged,
      rewritten,
      scheduled: deployment.jobs - jobs,
      reserved: reserved.databaseQueries ?? 0,
      predicted: born ? 0 : (reserved.documentsWritten ?? 0),
      unfolded: born
        ? store.count("chunkRows") + store.count("chunkHeads")
        : stand === "deferred"
          ? this.fields * this.rows - store.count("chunkRows")
          : store.count("chunkRows") +
            Math.max(0, this.fields * this.rows - store.count("chunkHeads")),
      moved:
        stand === "kept" || stand === "replaced"
          ? read
          : stand === "member" && !refused
            ? this.fields * this.rows - raw
            : 0,
      past: store.past,
    };
  }

  /** {@link Unviewed}: a call of two records, the first naming the held field of one row and the
   * second that of each other row, every one unstarted, so the call's check reads each again in its
   * transaction (docs/spec/fields/log.yaml, Behind) as the first record's turn begins, holding back
   * the first record's settle, log and hold and Convex's warning line as the push does
   * (`server/call.ts`, `#holding`; docs/spec/runtime/limits/transactions.yaml, Viewed). */
  async viewed(): Promise<Unviewed> {
    const { store, deployment } = this.#open();
    await store.write(async (ctx) => {
      await ctx.db.insert("contracts", {
        wire: CURRENT_WIRE_CONTRACT_ID,
        resetting: false,
        epoch: "carry",
        first: true,
      });
      await ctx.db.insert("keys", { secret: new Uint8Array(32).fill(7).buffer });
    });
    const seed = digest(this.shape.items);
    const entry = (rowId: string, counter: number): HeldField => ({
      table: TABLE,
      rowId,
      name: "f0",
      field: Lineage.ref(TABLE, rowId, "f0"),
      counter,
      rows: [],
      pair: { seed },
    });
    const rowIds = Array.from({ length: this.rows }, (_, at) => Carry.#row(at));
    const [head = "", ...rest] = rowIds;
    const first = [entry(head, 1)];
    const second = rest.map((rowId) => entry(rowId, 2));
    const reserve = Meter.plus(
      Meter.plus(Meter.SETTLE, Meter.LINE),
      Meter.chunks(
        {
          fields: 1,
          rows: 1,
          bodies: Meter.bodies(this.shape.kind, this.shape.items),
          content: Meter.content(this.shape.kind, this.shape.items),
          bytes: 0,
          written: 0,
          started: { ...NONE, keyed: 0 },
        },
        NONE,
        true,
      ),
    );
    return await store.write(async (ctx) => {
      const heads: Heads = Reflect.construct(Heads, [
        deployment.ctx(ctx, store.now),
        deployment.installation,
        CALL,
        Carry.#places(deployment, [...first, ...second]),
        [first, second],
      ]);
      await heads.reads(
        1,
        new Set([Lineage.ref(TABLE, head, "f0")]),
        true,
        new Set([`${TABLE}\u0000${head}`]),
        async () => undefined,
        undefined,
        new Set(),
        new Set(),
        reserve,
      );
      const checked = ctx.used.databaseQueries;
      const viewed = second.filter(({ field }) => heads.held(field) !== undefined).length;
      const cut = heads.unviewed(
        new Set(second.map(({ field }) => field)),
        new Set(rest.map((rowId) => `${TABLE}\u0000${rowId}`)),
      );
      const pushed = { ...Carry.#pushed(first[0] ?? Carry.#none()), held: first };
      if ((await heads.prepare(pushed, async () => undefined)).kind !== "ready")
        throw new EmbeddedInvariantError("carry: the first record refused");
      await heads.judge(
        pushed,
        () => undefined,
        () => undefined,
      );
      await heads.log(() => true);
      return {
        rows: second.length,
        viewed,
        cut,
        checked,
        spent: ctx.used.databaseQueries,
        reserved: reserve.databaseQueries ?? 0,
      };
    });
  }

  /** {@link Crossing}: one record naming the held field of each of the call's rows, unstarted, as
   * the push's meter holds back its hold before the record runs (`server/call.ts`, `#holds`): each
   * field's documents from the value the call's check read ({@link Heads.held}), its row's. */
  async crossing(): Promise<Crossing> {
    const { store, deployment } = this.#open();
    const rowIds = Array.from({ length: this.rows }, (_, at) => Carry.#row(at));
    const entries: HeldField[] = rowIds.flatMap((rowId) =>
      this.#names.map((name) => ({
        table: TABLE,
        rowId,
        name,
        field: Lineage.ref(TABLE, rowId, name),
        counter: 1,
        rows: [],
        pair: { seed: digest(this.shape.items) },
      })),
    );
    const before = store.now;
    let predicted = 0;
    let refusal: { code: unknown; refusal: unknown } | undefined;
    try {
      await store.write(async (ctx) => {
        const heads: Heads = Reflect.construct(Heads, [
          deployment.ctx(ctx, store.now),
          deployment.installation,
          CALL,
          Carry.#places(deployment, entries),
          [entries],
          new Set<string>(),
        ]);
        await heads.reads(
          1,
          new Set(entries.map(({ field }) => field)),
          true,
          new Set(rowIds.map((rowId) => `${TABLE}\u0000${rowId}`)),
          async () => undefined,
        );
        let bodies = 0;
        let content = 0;
        let started = 0;
        for (const { field, name } of entries) {
          const held = heads.held(field);
          const kind = deployment.installation.kinds.get(TABLE)?.get(name);
          if (kind === undefined)
            throw new EmbeddedInvariantError("carry: a held field undeclared");
          bodies += Meter.bodies(kind, held?.value ?? null);
          content += Meter.content(kind, held?.value ?? null);
          if (held?.started === true) started += 1;
        }
        const reserve = Meter.chunks(
          {
            fields: entries.length,
            rows: this.rows,
            bodies,
            content,
            bytes: 0,
            written: 0,
            started: { fields: started, rows: started, keyed: 0 },
          },
          NONE,
          true,
        );
        predicted = reserve.documentsWritten ?? 0;
        Meter.held(Carry.#fresh(), reserve);
      });
    } catch (error) {
      if (!(error instanceof ConvexError)) throw error;
      const data = recordOf(error.data);
      refusal = { code: data?.code, refusal: data?.refusal };
    }
    return {
      rows: this.rows,
      predicted,
      ...(refusal === undefined ? {} : { refusal }),
      committed: store.now - before,
    };
  }

  /** A transaction's metrics before it spent any. */
  static #fresh(this: void): TransactionMetrics {
    const fresh = (metric: Metric) => ({ used: 0, remaining: Limit.OF[metric] });
    return {
      bytesRead: fresh("bytesRead"),
      bytesWritten: fresh("bytesWritten"),
      databaseQueries: fresh("databaseQueries"),
      documentsRead: fresh("documentsRead"),
      documentsWritten: fresh("documentsWritten"),
      functionsScheduled: fresh("functionsScheduled"),
      scheduledFunctionArgsBytes: fresh("scheduledFunctionArgsBytes"),
      filesWritten: fresh("filesWritten"),
      fileWriteBytes: fresh("fileWriteBytes"),
      filesRead: fresh("filesRead"),
      fileReadBytes: fresh("fileReadBytes"),
    };
  }

  /** {@link Siblings}: where `started`, a call before them named both fields and held them. */
  async siblings(started: boolean): Promise<Siblings> {
    const { store, push } = await this.#pusher();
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

  /** {@link Reruns}: every held field of the call's row started by one push of {@link WRITER},
   * then a second push of it naming the first field alone. */
  async reruns(): Promise<Reruns> {
    const { store, deployment, push } = await this.#pusher();
    await push(WRITER, this.#names, 1);
    const rowId = Carry.#row(0);
    const opened = async (
      read: (answers: Answers) => Promise<unknown>,
    ): Promise<readonly Read[]> => {
      const at = store.now;
      await store.write(async (ctx) => {
        await read(
          Reflect.construct(Answers, [
            Reflect.construct(ConvexReads, [deployment.ctx(ctx, store.now)]),
          ]),
        );
      });
      const reads = store.footprint.reads;
      store.drop(at);
      return reads;
    };
    const answers: (readonly Read[])[] = [];
    for (const name of this.#names)
      answers.push(
        await opened((answers) =>
          answers.chunks(
            Lineage.ref(TABLE, rowId, name),
            this.shape.kind,
            this.shape.items,
            undefined,
            undefined,
            WRITER,
          ),
        ),
      );
    const markers = await opened(async (answers) => {
      await answers.markers(WRITER);
      await answers.admitted(WRITER);
    });
    const second = await push(WRITER, ["f0"], 2);
    const again = (each: readonly (readonly Read[])[]): number =>
      each.filter((reads) => store.overlap(reads, second.writes).length > 0).length;
    return {
      open: this.#names.length,
      again: again(answers),
      writer: again([markers]),
      read: answers.reduce((sum, reads) => sum + reads.length, 0) / Math.max(1, answers.length),
    };
  }

  /** A store holding the deployment's contract and secret, and a push of `writer` naming `names`
   * of the call's first row, each a held field at `counter` with no ops, answering its footprint. */
  async #pusher(): Promise<{
    store: Versions;
    deployment: Deployment;
    push: (
      writer: string,
      names: readonly string[],
      counter: number,
    ) => Promise<{ reads: readonly Read[]; writes: readonly Write[] }>;
  }> {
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
        pair: { seed: digest(this.shape.items) },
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
        await heads.judge(
          pushed,
          () => undefined,
          () => undefined,
        );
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
    return { store, deployment, push };
  }

  /** {@link Lists}: one record writing each of the call's rows, each an insert holding one held
   * field, through the deployment's own decode of what its device sends and encode of what it
   * answers and hands its transport. */
  lists(): Lists {
    const rows = this.rows;
    const same = (left: Value, right: Value): boolean =>
      JSON.stringify(convexToJson(left)) === JSON.stringify(convexToJson(right));
    const ids = Array.from({ length: rows }, (_, at) => {
      const bits = new Uint8Array(16);
      new DataView(bits.buffer).setUint32(12, at + 1);
      return Minted.text(TABLE, bits);
    });
    const held: HeldField[] = ids.map((rowId) => ({
      table: TABLE,
      rowId,
      name: "f0",
      field: Lineage.ref(TABLE, rowId, "f0"),
      counter: 1,
      rows: [],
      pair: { seed: digest([]) },
    }));
    const record = {
      n: "notes:add",
      a: {},
      c: 1,
      k: 1,
      s: "seed",
      t: 0,
      p: new Uint8Array(8).buffer,
    };
    const sent: SentRecord = {
      ...record,
      i: ids.join(","),
      h: Paged.encode(held.map((entry) => ({ ...entry, rows: Paged.encode(entry.rows) }))),
    };
    const decoded = decodeSent(sent);
    const pushed = Carry.#pushed(held[0] ?? Carry.#none());
    const inserted = Inserts.decode(decoded.inserts).map(({ ordinal, table }, at) => ({
      ordinal,
      table,
      id: `${TABLE}:${at + 1}`,
    }));
    const changes = inserted.map(({ id }) => ({ table: TABLE, rowId: id, fields: {} }));
    const answer: RecordAnswer = {
      outcome: "none",
      readyThrough: 1,
      rows: changes,
      effects: { inserts: Taken.encode(inserted) },
      held: Judged.encode(held.map(() => ({ verdict: "applied" as const }))),
    };
    const answered = encodeAnswer(answer, 1);
    const written = inserted.map(({ id }) => ({ table: TABLE, rowId: id }));
    const transport = {
      replay: {
        replicaId: WRITER,
        replicaRoot: WRITER,
        contractId: CURRENT_WIRE_CONTRACT_ID,
        epoch: null,
        acked: 0,
        seq: 1,
        pushed: { ...pushed, inserts: decoded.inserts, held: decoded.held ?? [] },
        written,
        tails: [],
        woken: [],
        named: [],
        numbers: [],
        unmetered: { databaseQueries: 0, documentsRead: 0, bytesRead: 0 },
        heads: held.map(({ table, rowId, name }) => ({ table, rowId, name, digest: "d" })),
      },
    };
    const crossed = Crossed.encode(mutationTransportValidator(), transport);
    const replayed: Replayed = {
      ...answer,
      written,
      tails: [],
      woken: [],
      born: [],
      named: [],
      numbers: [],
      unmetered: { databaseQueries: 0, documentsRead: 0, bytesRead: 0 },
      contexts: 1,
      admission: null,
    };
    const returned = Crossed.encode(transportedValidator(), replayed);
    const rowsOf = inserted.map(({ id }) => ({ table: TABLE, rowId: id }));
    const fields = inserted.map(({ id }) => Lineage.ref(TABLE, id, "f0"));
    const push = {
      flat: Versions.most({
        envelope: { inserts: ids },
        filed: [TABLE],
        effects: { inserts: inserted },
        fence: rowsOf,
        bump: rowsOf,
        answer: { born: fields, effects: { inserts: inserted } },
      }),
      sent: Versions.most({
        envelope: Envelopes.of(WRITER, CURRENT_WIRE_CONTRACT_ID, decoded),
        filed: [TABLE],
        effects: { inserts: Taken.encode(inserted) },
        fence: Paged.encode(rowsOf),
        bump: Paged.encode(rowsOf),
        answer: { born: Paged.encode(fields), effects: { inserts: Taken.encode(inserted) } },
        collect: {
          rows: Rows.encode(
            rowsOf.map((row) => ({ ...row, fields: [Lineage.ref(TABLE, row.rowId, "f0")] })),
          ),
        },
      }),
    };
    const containers = {
      ...(held[0] ?? Carry.#none()),
      rows: Array.from({ length: rows }, (_, at) => ({
        address: [`c${at}`],
        row: new Uint8Array([at & 255]).buffer,
      })),
    };
    const one: SentRecord = {
      ...record,
      h: Paged.encode([{ ...containers, rows: Paged.encode(containers.rows) }]),
    };
    const entry = {
      flat: Versions.most({ ...record, h: [containers] }),
      sent: Versions.most(one),
      decoded: same(decodeSent(one).held ?? [], [containers]),
    };
    return {
      rows,
      push,
      entry,
      record: {
        flat: Versions.most({ ...record, i: ids, h: held }),
        sent: Versions.most(sent),
        decoded: decoded.inserts === ids.join(",") && same(decoded.held ?? [], held),
      },
      answer: {
        flat: Versions.most({ ...answer, effects: { inserts: ids }, held: ids }),
        sent: Versions.most(answered),
      },
      replay: {
        flat: Versions.most(transport),
        sent: Versions.most(crossed),
        decoded: same(Crossed.decode(mutationTransportValidator(), crossed), transport),
      },
      replayed: {
        flat: Versions.most(replayed),
        sent: Versions.most(returned),
        decoded: same(Crossed.decode(transportedValidator(), returned), replayed),
      },
      bytes: DocumentSize.value([sent, answered, crossed, returned]),
    };
  }

  /** A row's id as long as a hosted id may be, as its receipt keeps it. */
  static #hosted(this: void, rowId: string): string {
    return rowId.padEnd(LIMITS.longestId, "0");
  }

  /** {@link Wide.receipt} of `docs`, the receipts the call left. */
  static #receipt(
    this: void,
    docs: readonly Doc[],
    answered: readonly Bare[],
  ): NonNullable<Wide["receipt"]> {
    let bytes = 0;
    let most = 0;
    const parts: Receipt[] = [];
    for (const doc of docs) {
      bytes = Math.max(bytes, DocumentSize.measure(doc, LIMITS.longestId));
      most = Math.max(most, Versions.most(doc));
      const entries: unknown = doc.entries;
      if (Array.isArray(entries)) parts.push(...entries);
    }
    const [first] = parts;
    if (first === undefined)
      return {
        documents: docs.length,
        bytes,
        most,
        before: 0,
        verdicts: 0,
        bare: 0,
        repeated: answered.length === 0,
      };
    const bare = parts.flatMap((part) => Paged.decode(part.bare ?? []));
    const key = ({ field, digest, own }: Bare): string => `${field}\u0000${digest}\u0000${own}`;
    const kept = new Set(bare.map(key));
    const repeated =
      bare.length === answered.length && answered.every((each) => kept.has(key(each)));
    const held = Judged.decode({
      each: parts.map((part) => part.held?.each ?? "").join(""),
      ...(first.held?.code === undefined ? {} : { code: first.held.code }),
      corrections: Paged.encode(
        parts.flatMap((part) => Paged.decode(part.held?.corrections ?? [])),
      ),
    });
    const inserts = Taken.decode(parts.map((part) => part.effects?.inserts ?? "").join(""));
    const spelled = {
      ...first,
      ...(first.effects === undefined
        ? {}
        : {
            effects: {
              ...first.effects,
              inserts: inserts.flatMap((id, ordinal) =>
                id === null ? [] : [{ ordinal, table: TABLE, id }],
              ),
            },
          }),
      held,
    };
    const before = DocumentSize.measure(
      { writer: WRITER, from: first.counter, through: first.counter, entries: [spelled] },
      LIMITS.longestId,
    );
    const verdicts = held.filter(({ verdict }) => verdict !== "applied").length;
    return { documents: docs.length, bytes, most, before, verdicts, bare: bare.length, repeated };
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
          if (at === 1) seen = stands.get(TABLE, Carry.#row(0), rows).get("f0") ?? this.shape.items;
          const pushed = Carry.#pushed(entry);
          if ((await heads.prepare(pushed, async () => undefined)).kind !== "ready")
            throw new EmbeddedInvariantError(`carry: record ${at + 1} refused`);
          await heads.judge(
            pushed,
            () => undefined,
            () => undefined,
          );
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
      return stood.find((entry) => entry.name === name)?.read ?? this.shape.items;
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
