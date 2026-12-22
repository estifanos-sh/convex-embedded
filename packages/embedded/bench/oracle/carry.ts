/**
 * `carry`'s `wide` row: one record naming every field of one row (or one field of each of many
 * rows) through `component/chunked/push.ts`'s `Push` over the deployment's call path, unstarted
 * and started, counted in the store's index ranges and point reads, its check, log and hold among
 * them (docs/spec/fields/log.yaml, Prepared; docs/spec/fields/merge.yaml, Reads). Each field is a
 * list whose row holds items without ids, so `render(S)`, which stamps them, is never the row's
 * value and every field is handed.
 */
import { type Value } from "convex/values";

import { Meter } from "../../src/component/meter";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { Lineage } from "../../src/component/sequenced/lineage";
import { digest } from "../../src/component/chunked/version";
import { DocumentSize } from "../../src/lib/size";
import { Limit } from "../../src/lib/limit";
import { type HeldField } from "../../src/server/batch";
import { Paged } from "../../src/server/paged";
import { Judged } from "../../src/component/sequenced/judged";
import { Taken } from "../../src/component/sequenced/taken";
import { Receipts } from "../../src/component/sequenced/receipts";
import type { Bare, Receipt } from "../../src/component/sequenced/answers";
import { LIMITS } from "../../src/lib/limits";
import type { Left } from "../../src/component/chunked/heads";
import { Unpushed } from "../../src/component/chunked/unpushed";
import { Carried as Run, type HeadsAnswer, type HeadsArgs } from "./carried";
import type { Kind } from "../../src/sequence/schema";
import { equalValues } from "../../src/sequence/values";
import { Deployment } from "./deployment";
import { type Ctx, type Doc, Versions } from "./store";

const TABLE = "notes";
const WRITER = "c1".repeat(16);
const ITEMS: Value = [
  { k: "t1", v: 0 },
  { k: "t2", v: 1 },
];
const NONE = { fields: 0, rows: 0 };
/** What a record's handler left of a held field, as its run hands it to `fields.push`. */
const UNWRITTEN: Left = { kind: "unwritten" };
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

interface Spent {
  readonly ranges: number;
  readonly gets: number;
}

/** How the rows a wide record names stand before it: holding no chunk (`unstarted`), started by a
 * call before it that named every field and held it (`started`), inserted by the record's own run
 * (`born`), so the hold keeps no chunk document of theirs (docs/spec/fields/log.yaml, Born), or
 * inserted and deleted by it (`gone`). `reborn` counts the first later write: a call before the record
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
  /** The bytes the call wrote, as Convex counts its 16 MiB, where it ran. */
  readonly bytes: number;
  /** The documents the meters hold back for the record's held fields (`Meter.chunks`): the once
   * term and each field's, a started one's writing no start; never its containers', which the hold
   * measures as it writes them (docs/spec/fields/log.yaml, Hold); none of rows the record
   * inserts, whose writes are its handler's. */
  readonly predicted: number;
  /** The fields left unfolded after the call, logged for the settle or holding no control: none
   * where its hold folded every field; of `born` and `gone` rows, every one logged or keeping a
   * control, none where the hold kept them bare or dropped them (docs/spec/fields/log.yaml, Born). */
  readonly unfolded: number;
  /** The fields the call left logged for the settle: every one where its hold rolled back past
   * Convex's limits (docs/spec/fields/log.yaml, Hold), none where it folded each. */
  readonly logged: number;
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

export class Carry {
  /** Rows a record inserts that its run has not inserted yet. */
  readonly #unborn = new Set<string>();

  /** `shape`: the held fields' kind and the items without ids each row holds. */
  constructor(
    private readonly fields: number,
    private readonly rows = 1,
    private readonly shape: Shape = LIST,
  ) {}

  static #row(this: void, at: number): string {
    return `${TABLE}:${at + 1}`;
  }

  get #names(): string[] {
    return Array.from({ length: this.fields }, (_, at) => `f${at}`);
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

  #open(): { store: Versions; deployment: Deployment } {
    const store = new Versions((table, _, id) => this.#outside(table, id));
    const deployment = new Deployment(store, TABLE, this.#names, this.shape.kind);
    return { store, deployment };
  }

  /** One call's run of the record holding `entries` in `ctx`'s transaction as `server/runs.ts`
   * makes it: its rows read before it runs, its held fields carried as its handler `left` them,
   * and its run's one `fields.push`, whose folds the run writes into its rows (`server/carry.ts`),
   * rolled back whole where the push throws; with what the push was handed. */
  async #carried(
    ctx: Ctx,
    deployment: Deployment,
    entries: readonly HeldField[],
    left: (entry: HeldField) => Left = () => UNWRITTEN,
    writer = WRITER,
    handle: (run: Run) => Promise<void> = async () => undefined,
  ): Promise<{ answer: HeadsAnswer; args: HeadsArgs }> {
    const run: Run = Reflect.construct(Run, [
      deployment.ctx(ctx, ctx.version),
      deployment.installation,
      { writer, forget: [], whole: false },
      undefined,
      [...this.#unborn].map((rowId) => ({ table: TABLE, rowId })),
    ]);
    const bases = {
      stale: (): boolean => true,
      stood: async (table: string, rowId: string) =>
        await deployment.stood(ctx.version, table, rowId),
    };
    await run.read(entries, bases);
    await handle(run);
    run.add({
      counter: entries[0]?.counter ?? 0,
      wrote: entries.flatMap((entry) =>
        left(entry).kind === "unwritten" ? [] : [{ table: entry.table, rowId: entry.rowId }],
      ),
      held: entries.map((entry) => ({ ...entry, left: left(entry) })),
    });
    const args = run.take();
    const answer = await deployment.push(ctx, ctx.version, args);
    await run.enter(answer);
    return { answer, args };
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
        ? { ...NONE, bytes: 0, started: NONE }
        : {
            fields,
            rows: this.rows,
            bytes: 0,
            started: stand === "started" ? { fields, rows: this.rows } : NONE,
          },
      born ? { fields, rows: this.rows } : NONE,
      true,
    );
    const holding = Meter.plus(Meter.file({ epoch: true, answered: true }, 0), reserved);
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
        | "logged"
        | "written"
        | "rewritten"
        | "predicted"
        | "scheduled"
        | "moved"
        | "past"
        | "receipt"
        | "charged"
        | "bytes"
      >
    > =>
      await store.write(async (ctx) => {
        const entries = held(counter);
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
        let checked = began;
        let handled = began;
        let inserting = false;
        const handle = async (run: Run): Promise<void> => {
          checked = spent();
          if (handler) {
            const cap =
              ctx.used.databaseQueries +
              LIMITS.indexRanges -
              charging -
              (holding.databaseQueries ?? 0) +
              (Meter.written({
                started: stand === "started" ? { fields, rows: this.rows } : NONE,
              }).databaseQueries ?? 0);
            for (const rowId of rowIds) {
              await ctx.db.get(TABLE, rowId);
              await ctx.db.patch(TABLE, rowId, { touched: counter });
              if (ctx.used.databaseQueries > cap) throw new Error(Limit.text("databaseQueries"));
            }
          }
          inserting = this.#unborn.size > 0;
          for (const rowId of this.#unborn)
            await ctx.db.insert(TABLE, {
              _id: rowId,
              ...(stand === "replaced"
                ? Object.fromEntries(this.#names.map((name) => [name, this.shape.items]))
                : {}),
            });
          if (stand === "gone") {
            for (const rowId of this.#unborn) await ctx.db.delete(TABLE, rowId);
            run.drop([...this.#unborn].map((rowId) => ({ table: TABLE, rowId })));
          }
          // As a push's run does, the record's receipt is filed before its push keeps its
          // verdicts and bare fields on it.
          if (inserting) {
            const { receipts, row }: Awaited<ReturnType<typeof Receipts.open>> =
              await Reflect.apply(Receipts.open, undefined, [ctx.db, WRITER]);
            receipts.file({
              counter,
              at: ctx.db.vars.commitTs,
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
            await receipts.kept(row);
          }
          handled = spent();
        };
        const carried = await this.#carried(
          ctx,
          deployment,
          entries,
          (): Left =>
            stand === "replaced"
              ? { kind: "wrote", digest: digest(this.shape.items), value: this.shape.items }
              : UNWRITTEN,
          WRITER,
          handle,
        ).catch((error: unknown) => {
          const unpush = Unpushed.decode(error);
          if (unpush?.kind !== "refused" || stand !== "member") {
            if (error instanceof Error && error.message === Limit.text("databaseQueries")) {
              short = error.message;
              return undefined;
            }
            throw error;
          }
          refused = true;
          return undefined;
        });
        if (stand !== "gone") this.#unborn.clear();
        if (carried === undefined)
          return {
            check: less(checked, began),
            view: deployment.spent.get("chunks:view") ?? none,
            admit: none,
            log: none,
            hold: none,
          };
        const { answer } = carried;
        const landed = Paged.decode(answer.landed);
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
        if (stand === "kept")
          read = Paged.decode(answer.entered).filter(
            ({ value }) => value !== undefined && !equalValues(value, NAMED),
          ).length;
        const log = deployment.spent.get(Deployment.PUSH) ?? none;
        charged = ctx.used.databaseQueries - charging;
        return {
          check: less(checked, began),
          view: deployment.spent.get("chunks:view") ?? none,
          admit: less(handled, checked),
          log,
          hold: less(less(spent(), handled), log),
        };
      });
    await store.write(async (ctx) => {
      await ctx.db.insert("contracts", {
        wire: CURRENT_WIRE_CONTRACT_ID,
        status: { kind: "begun", epoch: "carry", first: true },
        secret: new Uint8Array(32).fill(7).buffer,
      });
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
    const phases = await call(stand === "started" || stand === "reborn" ? 2 : 1).catch(
      (error: unknown) => {
        const data: unknown = Reflect.get(Object(error), "data");
        const message: unknown = Reflect.get(Object(data), "message");
        if (Reflect.get(Object(data), "refusal") !== "limitExceeded" || typeof message !== "string")
          throw error;
        short = message;
        const none = { ranges: 0, gets: 0 };
        return { check: none, view: none, admit: none, log: none, hold: none };
      },
    );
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
        logged: 0,
        moved: 0,
        past: new Map(),
        refused: short,
        bytes: 0,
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
        : store.count("chunkRows") +
          Math.max(0, this.fields * this.rows - store.count("chunkHeads")),
      logged: store.count("chunkRows"),
      moved:
        stand === "kept" || stand === "replaced"
          ? read
          : stand === "member" && !refused
            ? this.fields * this.rows - raw
            : 0,
      past: store.past,
      bytes: store.spent?.bytesWritten ?? 0,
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
}
