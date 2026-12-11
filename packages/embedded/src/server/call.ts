import { ConvexError, type Value } from "convex/values";
import type { GenericDataModel, GenericDocument, GenericMutationCtx } from "convex/server";

import { ReplicaWriter } from "../component/replicawriter";
import { type Bodied, type Counted, Meter, type Opened } from "../component/meter";
import { type Entry as OutcomeEntry, Outcome } from "../component/outcome";
import type { Dropped } from "../component/sequenced/collect";
import { Claim } from "../component/sequenced/claim";
import { Lineage } from "../component/sequenced/lineage";
import { Handed } from "../component/sequenced/handed";
import type { Refused } from "../component/sequenced/answers";
import {
  CURRENT_WIRE_CONTRACT_ID,
  EMBEDDED_PROTOCOL_MISMATCH,
  EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
  type WireContractId,
} from "../contract/wire";
import { Hex } from "../lib/digest";
import { hostedError } from "../lib/error";
import { Digests } from "./digests";
import { Same } from "./same";
import { Packed } from "./packed";
import { Limit, type Usage } from "../lib/limit";
import { LIMITS } from "../lib/limits";
import { record as recordOf } from "../lib/record";
import { DocumentSize } from "../lib/size";
import { Writer } from "../sequence/id";
import { Schema } from "../sequence/schema";
import { Fold } from "../sequence/chunk/fold";
import {
  type Batch,
  type BatchAnswer,
  type HeldAdmission,
  type HeldAnswer,
  type HeldCall,
  type Landed,
  encodeAnswer,
  Envelopes,
  type Failed,
  mutationTransportValidator,
  type Ran,
  ranValidator,
  type RecordAnswer,
  type Replayed,
  type RunRequest,
  runValidator,
  type Stood,
  transportedValidator,
} from "./batch";
import { Crossed } from "./crossed";
import { Judged, LETTER } from "../component/sequenced/judged";
import { Inserts } from "./inserts";
import { Paged } from "./paged";
import { Bases } from "./bases";
import { Chain } from "./chain";
import { Push, type Prepared, type Preparation } from "../component/chunked/push";
import { Installed } from "./source";
import { Folds, type Place } from "./folds";
import { Lineages } from "./lineage";
import { type Miss, Missed } from "./missed";
import { Overtaken } from "./overtaken";
import { Unjudged } from "./unjudged";
import { Trial } from "../component/chunked/trial";
import { Untried } from "./untried";
import type { Installation } from "./installation";
import { Marks } from "./marks";
import { Plan } from "./plan";
import { Principal } from "./principal";
import { assertReplicated } from "./query";
import { Runs } from "./runs";
import { Settle } from "./settle";
import { Transport } from "./transport";
import type {
  Born,
  Collected,
  Deferred,
  Delta,
  Hold,
  Reads as Needed,
  Snapshot,
  Tail,
} from "../../../../docs/spec/fields/log.yaml";
import type { Refused as Reclaimed, Resent, Sealed } from "../../../../docs/spec/sync/reclaim.yaml";
import type { Pushed } from "../../../../docs/spec/sync/reset.md";
import type {
  Admitted,
  Held as HeldLaw,
  Run,
  Runs as RunsLaw,
} from "../../../../docs/spec/mutations/replay.yaml";
import type {
  Carried,
  Refused as RefusedLaw,
  Stub,
  Untyped,
} from "../../../../docs/spec/sync/push.yaml";
import type { Cut } from "../../../../docs/spec/fields/merge.yaml";
import type { Partitioned, Resend } from "../../../../docs/spec/mutations/admission.yaml";
import type { Hosted } from "../../../../docs/spec/sync/status.yaml";
import type {
  Guarded,
  Line,
  Replay,
  Room,
  Started,
  System,
  Viewed,
} from "../../../../docs/spec/runtime/limits/transactions.yaml";

const PUSH = "embedded:push";
type Ctx = GenericMutationCtx<GenericDataModel>;
type Entry = Batch["records"][number];

/** What a shared run holds of each record it runs, to settle it and to cut the run to size. */
interface Held {
  pushed: Entry;
  record: Entry;
  refs: ReadonlySet<string>;
  names: ReadonlySet<string>;
  bytes: number;
  judging: boolean;
}

/** What a record's held fields add to its log and hold ({@link Meter.chunks}). */
interface Terms {
  read: Bodied;
  born: Counted;
  once: boolean;
}

/** What a record's run reads once its admission and lookups are paid. */
interface Bound {
  fields: Entry["fields"];
  rows: Partial<Usage>;
  authored: Record<string, unknown>;
  limits: Awaited<ReturnType<Meter["residual"]>>;
  /** What the record holds back past its handler ({@link Viewed}). */
  reserve: Partial<Usage>;
  began: number;
  room: number;
}

/**
 * One push call's run of a batch: {@link Run}, {@link Pushed}, {@link Admitted}, {@link Line},
 * {@link Reclaimed}, {@link Delta}, {@link Born}, {@link Started}, {@link System}, {@link Room},
 * {@link Sealed}, {@link Resent}.
 * It ends when every record is answered or the call's room is spent.
 */
export class Call {
  /**
   * What a call holds back once its first record ran: a refusal's reserve below the line at which
   * Convex warns of a transaction near its limits ({@link Meter.LINE}).
   */
  static readonly #LATER: Partial<Usage> = Meter.plus(Meter.SETTLE, Meter.LINE);
  /**
   * {@link Replay}: what a call's hold and log of its held fields read of the writer once, past
   * what their rows and fields read: its markers and admission row, the state's stamp, the receipt
   * its verdicts are kept on and the capability secret the hold opens (`contract/limits.ts`,
   * `heldIndexRanges`), a range each where the call's check did not read them before.
   */
  static readonly #WRITER = 5;
  readonly #meter: Meter;
  readonly #marks = new Marks();
  readonly #calling: number;
  readonly #opened: Opened = { count: 0, state: { kind: "open" } };
  readonly #guarded: Ctx;
  readonly #writer: ArrayBuffer;
  readonly #marked: { carried?: true };
  /**
   * The lineage pairs the call knows, the rows it wrote, and each row its records inserted by
   * hosted id to the id its device minted ({@link Answered}), each read through its getter, which
   * first takes in what {@link #taking} holds.
   */
  readonly #known: {
    readonly lineages: Lineages;
    readonly written: Map<string, { table: string; rowId: string }>;
    readonly minted: Map<string, string>;
  };
  /** {@link Shared}: what each record's inserts took, as its device and its replay named them,
   * held undecoded until a read of the call asks, so a call of one record decodes none of it. */
  readonly #taking: { readonly inserts: string; readonly taken: string }[] = [];
  readonly #plan: Plan;
  readonly #answers: RecordAnswer[] = [];
  readonly #result = { bytes: DocumentSize.value({ answers: [], room: 0 }), largest: 0 };
  readonly #tails = new Map<string, Handed>();
  readonly #woken = new Map<string, string>();
  readonly #born = new Map<string, unknown>();
  /** {@link Born}: each row a record the call runs inserts, by table and the id its replica
   * minted, and once its insert ran by its hosted id too. */
  readonly #inserted = new Set<string>();
  readonly #carried = new Map<number, NonNullable<Ran["refused"]>>();
  /** {@link Needed}: each row a record's replays alone missed, by the record's place in the call. */
  readonly #missed = new Map<number, Map<string, Miss>>();
  /** {@link Replay}: the held fields, and their rows, whose log and hold the call holds back. */
  readonly #logged = { fields: new Set<string>(), rows: new Set<string>() };
  /** {@link Resent}: each field a resent record's call held bare, as its receipt answers it. */
  readonly #bare = new Map<string, Landed>();
  #identity: string | undefined;
  #heads: Push | undefined;
  /** The counter the replica is settled through, once a record of this call was reclaimed. */
  #reclaimed: number | undefined;
  /** {@link Admitted} */
  #through: number | undefined;
  /** {@link HeldLaw}: the replica's admission row as the call's last settle left it. */
  #admission: HeldAdmission | undefined;
  #folds: Partial<Usage> = {};
  /** {@link Born}: of {@link #folds}, what the call holds back for its birth of the fields its
   * records' rows were born with, which writes after its hold. */
  #births: Partial<Usage> = {};
  #hold: Partial<Usage> = {};
  #costliest = 0;
  #cut = false;
  #unbounded = false;
  #bound = Number.POSITIVE_INFINITY;
  /** {@link Cut}: the record whose run wrote through the hosted path a held field an earlier record
   * of the call logged, which the call ends before ({@link Overtaken}). */
  #overtaken: number | undefined;
  /** {@link Deferred}: each record, by its counter, whose run rendered a held field's row the call
   * had not tried the hold of ({@link Unjudged}). */
  readonly #unjudged = new Set<number>();
  /** {@link Hold}: the rows a trial held with the call's records of them, which every later
   * record writing any column of one is tried with ({@link #judging}). */
  readonly #tried = new Map<string, { table: string; rowId: string }>();
  /** {@link Hold}: each record, by its counter, whose run wrote a row the call tried and its
   * trial did not hold ({@link Unjudged}), with those rows, which its trial holds since. */
  readonly #touched = new Map<number, { table: string; rowId: string }[]>();
  /** {@link Hold}: the rows a record of the call wrote by a held field and no trial held, whose
   * fold the hold at the call's end makes beside every column the call's records left in the row,
   * which every later record writing a plain column of one is tried with ({@link #judging}). */
  readonly #deferred = new Map<string, Miss>();
  /** {@link RunsLaw}: the most records the call hands its next run. */
  #reach = Number.POSITIVE_INFINITY;
  #formed = 0;
  #most: Partial<Usage> = {};
  #ran: Usage | undefined;
  #lookedMost = Meter.record([]);
  #unmetered = Meter.UNREAD;

  constructor(
    private readonly ctx: Ctx,
    private readonly request: Batch,
    private readonly installation: Installation,
    private readonly contractId: WireContractId,
  ) {
    this.#marked = request.carried === true ? { carried: true as const } : {};
    this.#writer = Writer.replica(request.replicaId).bytes.slice().buffer;
    this.#meter = new Meter(ctx);
    this.#calling = this.#marks.now();
    const { fields } = installation.component;
    this.#guarded = Meter.guard(ctx, installation.loads, this.#opened, [
      fields.refuse,
      fields.resent,
      fields.born,
    ]);
    this.#known = {
      lineages: new Lineages(this.#guarded, installation),
      written: new Map(),
      minted: new Map(),
    };
    this.#plan = new Plan(
      ctx,
      this.#guarded,
      installation,
      request,
      this.#writer,
      this.#marks,
      this.#lineages,
      this.#written,
      this.#tails,
    );
  }

  get #lineages(): Lineages {
    this.#take();
    return this.#known.lineages;
  }

  get #written(): Map<string, { table: string; rowId: string }> {
    this.#take();
    return this.#known.written;
  }

  get #minted(): ReadonlyMap<string, string> {
    this.#take();
    return this.#known.minted;
  }

  /** Takes in the rows each record in {@link #taking} took, in the records' order. */
  #take(): void {
    if (this.#taking.length === 0) return;
    const { lineages, written, minted } = this.#known;
    for (const { inserts, taken } of this.#taking.splice(0)) {
      const took = Inserts.taken(inserts, taken);
      for (const { table, id, localId } of took) {
        written.set(`${table}\u0000${id}`, { table, rowId: id });
        minted.set(id, localId);
      }
      lineages.hand(
        took.map(({ table, id, localId }) => ({ table, id, lineage: localId })),
        [],
      );
    }
  }

  async run(): Promise<BatchAnswer> {
    const { request } = this;
    this.#identity = (await Principal.open(this.#guarded))?.key;
    const key = this.#identity ?? EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY;
    if (request.partition === undefined ? request.acked < 0 : request.partition !== key)
      return {
        answers: request.records.map(() => encodeAnswer(Call.#unbound(), undefined)),
        room: await Call.#room(this.#meter, {}, undefined, {}, Meter.record([]), {
          bytes: 0,
          largest: 0,
        }),
        trace: await this.#trace(),
      };
    if (!(await this.#admit()))
      return {
        answers: [
          ...(request.asked ?? []).map(() => encodeAnswer(Call.#unbound(), undefined)),
          ...request.records.map(() => encodeAnswer(Call.#unbound(), undefined)),
        ],
        room: await Call.#room(this.#meter, {}, undefined, {}, Meter.record([]), {
          bytes: 0,
          largest: 0,
        }),
        trace: await this.#trace(),
      };
    if ((request.retired ?? []).length > 0)
      await this.#guarded.runMutation(this.installation.component.fields.seal, {
        ...(this.#identity === undefined ? {} : { identity: this.#identity }),
        root: request.replicaRoot,
        retired: request.retired ?? [],
      });
    if (
      request.held !== undefined &&
      request.held.writer !== Hex.encode(new Uint8Array(this.#writer))
    )
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "a push's held writer is not its replica's");
    if (request.held !== undefined) Call.#members(request.held.members);
    this.#heads = request.held === undefined ? undefined : await this.#open(request.held);
    for (let at = 0; !this.#cut && at < request.records.length; at += 1) {
      const step = await this.#record(at);
      if (step === "end") break;
      if (step === "cut") {
        this.#cut = true;
        break;
      }
      at += step;
    }
    return await this.#finish();
  }

  /** The call's held fields: every one its records name, each row its records name bound in one
   * lookup, with the rows its records run insert ({@link Born}). */
  async #open(call: HeldCall): Promise<Push> {
    const { request, installation } = this;
    const held = request.records.flatMap(({ held }) => held ?? []);
    const named = [...held, ...request.records.flatMap(({ unfolded }) => unfolded ?? [])];
    const rows = [...named, ...request.records.flatMap(({ fields }) => fields)];
    const inserted = request.records
      .filter(({ counter }) => this.#through === undefined || counter > this.#through)
      .flatMap(({ inserts }) =>
        Inserts.decode(inserts).map(({ table, localId }) => ({ table, rowId: localId })),
      );
    const bound = await this.#lineages.bindFields<{ table: string; rowId: string }>([
      ...rows,
      ...inserted,
    ]);
    const hosted = (at: number, rowId: string): string => bound[at]?.rowId ?? rowId;
    for (const { table, rowId } of bound.slice(rows.length))
      this.#inserted.add(`${table}\u0000${rowId}`);
    return new Push(
      new Installed(this.#guarded, installation),
      call,
      Push.places(
        installation.kinds,
        named.flatMap((place, at) =>
          "name" in place
            ? [
                {
                  field: place.field,
                  table: place.table,
                  rowId: hosted(at, place.rowId),
                  name: place.name,
                },
              ]
            : [],
        ),
        rows.flatMap(({ table, rowId }, at) =>
          at >= held.length && at < named.length
            ? []
            : [{ table, rowId: hosted(at, rowId), lineage: rowId }],
        ),
      ),
      request.records.map(({ held }) => held ?? []),
      this.#inserted,
    );
  }

  /**
   * The call's admit, its first component call ({@link Replay}): whether the replica is bound, and
   * the answers it asked for again, while the call's result has room for them.
   */
  async #admit(): Promise<boolean> {
    const { request } = this;
    if ((request.asked ?? []).length === 0) return true;
    const admitting = this.#marks.now();
    const { bound, answers, admission } = await this.#guarded.runMutation(
      this.installation.component.fields.admit,
      {
        replicaId: request.replicaId,
        ...(this.#identity === undefined ? {} : { identity: this.#identity }),
        root: request.replicaRoot,
        epoch: request.epoch,
        records: request.asked ?? [],
      },
    );
    this.#marks.add("admit", admitting);
    if (!bound) return false;
    this.#admission = admission;
    this.#through = admission?.readyThrough;
    for (const told of answers) {
      if (
        this.#answers.length > 0 &&
        this.#result.bytes + this.#result.largest > LIMITS.functionResultBytes
      ) {
        this.#cut = true;
        break;
      }
      this.#answer({ ...told, rows: [] });
      if (Outcome.cuts(told.outcome, { kind: "asked" }))
        this.#reclaimed = Math.max(this.#reclaimed ?? told.readyThrough, told.readyThrough);
    }
    return true;
  }

  /**
   * One record's turn: how far past it the next turn starts (a shared run answers several, a
   * rerun takes it again), or the call's end.
   */
  async #record(at: number): Promise<number | "cut" | "end"> {
    const { request, installation } = this;
    const lineages = this.#lineages;
    const pushed = request.records[at];
    if (pushed === undefined || at === this.#overtaken) return "end";
    const used = Meter.usage(await this.#meter.metrics());
    if (this.#ran !== undefined) this.#most = Meter.most(this.#most, this.#ran, used);
    this.#ran = used;
    if (this.#unbounded) {
      this.#answer(Call.#unbound());
      return 0;
    }
    if (this.#reclaimed !== undefined) {
      this.#answer({
        outcome: Outcome.told({ kind: "after" }),
        readyThrough: this.#reclaimed,
        rows: [],
      });
      return 0;
    }
    const began = this.#opened.count;
    const births = Math.ceil((this.#born.size + pushed.fields.length) / LIMITS.arrayItems);
    const room = LIMITS.pushContexts - this.#opened.count - LIMITS.settleContexts - births;
    if (
      at > 0 &&
      (this.#result.bytes + this.#result.largest > LIMITS.functionResultBytes || room < 1)
    )
      return "cut";
    if (this.#through !== undefined && pushed.counter <= this.#through)
      return await this.#resent(at);
    const rows = this.#rows(pushed);
    this.#hold = Meter.max(this.#hold, rows);
    const reserve = Meter.plus(
      Meter.plus(at === 0 ? {} : Meter.LINE, this.#reserve),
      Meter.max(
        Meter.plus(Meter.plus(Meter.SETTLE, Call.#stands(pushed)), this.#admits),
        Meter.plus(
          this.#folding(pushed),
          this.#held(pushed, false, this.#heads?.opened === false, this.#trials(pushed)),
        ),
      ),
    );
    const { args, reads: _reads, unfolded: _unfolded, ...rest } = pushed;
    lineages.clear();
    const ids = [args, pushed.fields.map(({ rowId }) => rowId)];
    const looked = Meter.record(lineages.asked(ids, pushed.inserts));
    this.#lookedMost = Meter.max(this.#lookedMost, looked);
    const need = Meter.plus(reserve, looked);
    const short = Meter.short(await this.#meter.metrics(), need);
    if (short !== undefined) {
      // The lookup a bound claim needs is the cost the record is short of, so it claims raw.
      if (at === 0) await this.#refuse(pushed, Runs.limited(short), [], false);
      return "cut";
    }
    const unrun = Call.#unrun(pushed, lineages.stray(pushed.fields));
    if (unrun !== undefined) {
      await this.#refuse(
        pushed,
        unrun,
        await this.#gone(
          (pushed.failed?.gone ?? []).filter(({ table }) => installation.kinds.has(table)),
        ),
      );
      return 0;
    }
    await lineages.find(ids, pushed.inserts);
    const authored = await lineages.bind(recordOf(args) ?? {});
    const fields = await lineages.bindFields(pushed.fields);
    if (await this.#unviewed(pushed, fields)) return "cut";
    const limits = await this.#meter.residual(
      Meter.plus(reserve, Meter.times(Meter.written(this.#terms(pushed).read), -1)),
    );
    const failed = this.#carried.get(at);
    const plan = this.#plan;
    let shared = false;
    try {
      assertReplicated(installation.manifest, pushed.functionName, "mutation");
      if (Object.hasOwn(authored, Transport.FIELD))
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          `Embedded mutation argument ${Transport.FIELD} is reserved.`,
        );
      if (failed !== undefined) throw new ConvexError({ [Transport.RUN]: failed });
      shared = true;
      if (plan.stale(at, at)) plan.prepared.delete(at);
      if (!plan.prepared.has(at)) await plan.prepare(at, room, this.#through ?? -1);
      if (plan.prepared.has(at) && plan.prepared.has(at + 1) && at + 1 < this.#bound)
        return await this.#shared(at, pushed, {
          fields,
          rows,
          authored,
          limits,
          reserve,
          began,
          room,
        });
      shared = false;
      plan.prepared.delete(at);
      const need = this.#needed(at, pushed);
      const {
        record: holdingRecord,
        preparing,
        stood,
      } = await this.#holding(
        pushed,
        true,
        fields,
        reserve,
        new Set(need.keys()),
        Meter.plus(reserve, Meter.times(this.#checks(pushed), -1)),
      );
      const withheld = this.#heads?.withheld(pushed.counter) ?? [];
      const refs = new Set([
        ...Call.#refs(fields),
        ...this.#owned([
          ...fields,
          ...(pushed.held ?? []),
          ...(holdingRecord.held ?? []),
          ...need.values(),
        ]),
      ]);
      if (preparing?.kind === "refused") {
        const { error, held } = this.#rejected(holdingRecord);
        await this.#refuse(pushed, error, [], true, held);
        return 0;
      }
      const judging = this.#judging(pushed);
      const trying = judging ? this.#trying(pushed) : new Map<string, Miss>();
      // A trial before the run has the record's whole room, its run's writes not yet live; only
      // the rows its run wrote of those the call tried need the trial after it, in its replay.
      const touched = new Set(
        (this.#touched.get(pushed.counter) ?? []).map((row) => Call.#at(row)),
      );
      const ahead = [...trying.keys()].filter((key) => !touched.has(key));
      if (ahead.length > 0) {
        const tried = await this.#heads?.trial([holdingRecord], new Set(ahead), this.#identity);
        const found = tried === undefined ? undefined : await this.#heads?.tried(tried);
        if (found !== undefined && !found.held) return await this.#unheld(at, pushed, found);
      }
      const trial =
        touched.size === 0
          ? undefined
          : await this.#heads?.trial([holdingRecord], touched, this.#identity);
      const alone = this.#marks.now();
      const reference = Transport.reference<"mutation">(pushed.functionName);
      const thrown = await this.ctx
        .runMutation(
          reference,
          {
            ...authored,
            [Transport.FIELD]: Crossed.encode(mutationTransportValidator(), {
              replay: {
                ...this.#marked,
                replicaId: request.replicaId,
                replicaRoot: request.replicaRoot,
                ...(this.#identity === undefined ? {} : { identity: this.#identity }),
                contractId: this.contractId,
                epoch: request.epoch,
                acked: request.acked,
                ...(request.from === undefined ? {} : { from: request.from }),
                seq: pushed.counter + 1,
                pushed: { ...rest, fields },
                written: this.#wrote([
                  ...fields,
                  ...(pushed.held ?? []),
                  ...(holdingRecord.held ?? []),
                ]),
                ...this.#logs,
                tails: [...refs].flatMap((field) => {
                  const tail = this.#tails.get(field);
                  return tail === undefined ? [] : [{ field, tail: tail.wire }];
                }),
                woken: [...refs].flatMap((field) => {
                  const job = this.#woken.get(field);
                  return job === undefined ? [] : [{ field, job }];
                }),
                named: lineages.given([authored, fields, rest]),
                numbers: lineages.numbers,
                unmetered: this.#unmetered,
                ...(at === 0 ? {} : { room }),
                ...(preparing === undefined ? {} : { heads: [...preparing.held] }),
                ...(judging || this.#fresh(pushed) ? { judged: true as const } : {}),
                ...this.#untried(trying),
                ...(trial === undefined ? {} : { trial }),
                ...(stood === undefined || stood.length === 0 ? {} : { stood }),
                ...(withheld.length === 0
                  ? {}
                  : { need: { tables: withheld, rows: Packed.encode(need.values()) } }),
                ...(this.#admission === undefined ? {} : { admission: this.#admission }),
                ...this.#shown(pushed),
              },
            }),
          },
          { transactionLimits: limits },
        )
        .then(
          (answer) => ({ answer }),
          (error: unknown) => {
            const tried = trial === undefined ? undefined : Trial.decode(error);
            if (tried === undefined) throw error;
            return { tried };
          },
        );
      if ("tried" in thrown) return await this.#unheld(at, pushed, thrown.tried);
      const replayed = Call.#replayed(thrown.answer);
      this.#marks.add("alone", alone);
      this.#counted(began, replayed, pushed);
      Transport.why("record", at, "alone");
      await this.#settled(pushed, replayed, await this.#judged(holdingRecord, replayed));
      for (const [key, row] of trying) this.#tried.set(key, row);
      this.#defer(pushed, trying);
      return 0;
    } catch (error) {
      return await this.#failed(error, at, pushed, shared, failed, fields);
    }
  }

  /** A shared run of the prepared records from `at`: how many past `at` it answered. */
  async #shared(at: number, pushed: Entry, first: Bound): Promise<number> {
    const { ctx, request } = this;
    const plan = this.#plan;
    const lineages = this.#lineages;
    const records: RunRequest["records"] = [];
    const held: Held[] = [];
    const counters = new Set<number>();
    const behind = new Set<string>();
    /** {@link Hold}: the rows the run's trial tries, which a later record of it writing one shares. */
    const tries = new Set<string>();
    let unheld: Entry | undefined;
    for (let next = at; next < Math.min(this.#bound, at + this.#reach); next += 1) {
      const record = request.records[next];
      const seen = plan.prepared.get(next)?.seen;
      if (record === undefined || seen === undefined || (next > at && plan.stale(next, at))) break;
      const fields = next === at ? first.fields : await lineages.bindFields(record.fields);
      if (next > at && (await this.#unviewed(record, fields))) break;
      const {
        record: holdingRecord,
        preparing,
        stood,
      } = await this.#holding(record, next === at, fields, first.reserve);
      if (preparing?.kind === "refused") {
        if (next === at) unheld = holdingRecord;
        else this.#heads?.drop(holdingRecord);
        break;
      }
      const { args: given, reads: _reads, unfolded: _unfolded, ...other } = record;
      const rows = next === at ? first.rows : this.#rows(record);
      const heads = preparing?.held;
      const judging =
        this.#judging(record) || this.#unborn(record).some((place) => tries.has(Call.#at(place)));
      if (judging) for (const place of this.#unborn(record)) tries.add(Call.#at(place));
      const entry: RunRequest["records"][number] = {
        functionName: record.functionName,
        args: next === at ? first.authored : await lineages.bind(recordOf(given) ?? {}, behind),
        seq: record.counter + 1,
        pushed: { ...other, fields },
        need: Meter.plus(
          Meter.plus(
            Meter.plus(Call.#LATER, this.#reserve),
            Meter.plus(rows, Call.#stands(record)),
          ),
          Meter.record([]),
        ),
        rows,
        seen: [...seen],
        ...this.#shown(record),
        ...(heads === undefined ? {} : { heads: heads.map((head) => Call.#left(head, counters)) }),
        ...(judging || this.#fresh(record) ? { judged: true as const } : {}),
        ...(stood === undefined || stood.length === 0 ? {} : { stood }),
      };
      records.push(entry);
      counters.add(record.counter);
      for (const id of Inserts.minted(record.inserts)) behind.add(id);
      const refs = Call.#refs([...fields, ...Bases.beside(this.installation, fields)]);
      held.push({
        pushed: record,
        record: holdingRecord,
        refs,
        names: new Set([
          ...refs,
          ...[...fields, ...(record.held ?? [])].map(
            ({ table, rowId }) => `${table}\u0000${rowId}`,
          ),
        ]),
        bytes: DocumentSize.value(entry),
        judging,
      });
    }
    if (unheld !== undefined) {
      plan.prepared.clear();
      const { error, held: answers } = this.#rejected(unheld);
      await this.#refuse(pushed, error, [], true, answers);
      return 0;
    }
    this.#bound = Number.POSITIVE_INFINITY;
    const trying = new Map(
      held.flatMap(({ pushed: record, judging }) => (judging ? [...this.#trying(record)] : [])),
    );
    const trial =
      trying.size === 0
        ? undefined
        : await this.#heads?.trial(
            held.map(({ record }) => record),
            new Set(trying.keys()),
            this.#identity,
          );
    const reference = Transport.run(Transport.module(pushed.functionName));
    const tailed = (): RunRequest["tails"] =>
      [...new Set(held.flatMap(({ refs }) => [...refs]))].flatMap((field) => {
        const tail = this.#tails.get(field);
        return tail === undefined ? [] : [{ field, tail: tail.wire }];
      });
    const woke = (): RunRequest["woken"] =>
      [...new Set(held.flatMap(({ refs }) => [...refs]))].flatMap((field) => {
        const job = this.#woken.get(field);
        return job === undefined ? [] : [{ field, job }];
      });
    const uses = new Map<string, number>();
    for (const { names } of held)
      for (const name of names) uses.set(name, (uses.get(name) ?? 0) + 1);
    const named = (): RunRequest["rows"] =>
      [...uses.keys()].flatMap((name) => plan.gathered.get(name) ?? []);
    const carrying = (): NonNullable<RunRequest["chain"]> => {
      const met = new Set<string>();
      return records.flatMap((_, k) =>
        plan.chained(at + k).flatMap((field) => {
          if (met.has(field)) return [];
          met.add(field);
          const leaf = plan.leaves.get(field);
          return leaf === undefined || plan.prepared.get(at + k)?.prior.get(field) !== leaf.at
            ? []
            : [{ field, value: leaf.value }];
        }),
      );
    };
    const wrote = (): RunRequest["written"] =>
      this.#wrote([
        ...records.flatMap(({ pushed: { fields, held: named } }) => [...fields, ...(named ?? [])]),
        ...held.flatMap(({ record }) => record.held ?? []),
      ]);
    const run: RunRequest = {
      ...this.#marked,
      replicaId: request.replicaId,
      replicaRoot: request.replicaRoot,
      ...(this.#identity === undefined ? {} : { identity: this.#identity }),
      contractId: this.contractId,
      epoch: request.epoch,
      acked: request.acked,
      ...(request.from === undefined ? {} : { from: request.from }),
      written: wrote(),
      ...this.#logs,
      ...this.#untried(trying),
      woken: woke(),
      named: [],
      numbers: lineages.numbers,
      unmetered: this.#unmetered,
      room: first.room,
      ...(at === 0 ? { first: true as const } : {}),
      bytes: LIMITS.functionResultBytes - this.#result.bytes - this.#result.largest,
      rows: named(),
      tails: tailed(),
      chain: carrying(),
      records,
      ...(this.#admission === undefined ? {} : { admission: this.#admission }),
    };
    if (trial !== undefined) run.trial = Folds.crossing(trial, run.rows);
    run.named = lineages.given([records, run.rows]);
    const sizes = new Map([
      ...run.rows.map(
        (row) => [`${row.table}\u0000${row.rowId}`, DocumentSize.value(row)] as const,
      ),
      ...run.tails.map((tail) => [tail.field, DocumentSize.value(tail)] as const),
    ]);
    let over =
      DocumentSize.value([{ [Transport.FIELD]: Crossed.encode(runValidator(), run) }]) +
      held.reduce((sum, { bytes }) => sum + bytes, 0) -
      LIMITS.functionArgumentBytes;
    while (over > 0 && records.length > 1) {
      const popped = held.pop();
      records.pop();
      over -= popped?.bytes ?? 0;
      for (const name of popped?.names ?? []) {
        const left = (uses.get(name) ?? 0) - 1;
        if (left > 0) uses.set(name, left);
        else {
          uses.delete(name);
          over -= sizes.get(name) ?? 0;
        }
      }
    }
    run.records = records;
    run.written = wrote();
    run.woken = woke();
    run.rows = named();
    if (trial !== undefined) run.trial = Folds.crossing(trial, run.rows);
    run.named = lineages.given([records, run.rows]);
    run.tails = tailed();
    run.chain = carrying();
    this.#formed += 1;
    const running = this.#marks.now();
    const done: Ran = Crossed.decode(
      ranValidator(),
      await ctx.runMutation(
        reference,
        { [Transport.FIELD]: Crossed.encode(runValidator(), run) },
        { transactionLimits: first.limits },
      ),
    );
    this.#marks.add("run", running);
    this.#marks.merge(done.spent, "run");
    for (const [key, row] of trying) this.#tried.set(key, row);
    for (const { pushed: record } of held.slice(0, done.answers.length))
      this.#defer(record, trying);
    this.#reach =
      done.answers.length < records.length
        ? 2 * Math.max(1, done.answers.length)
        : 2 * records.length;
    const after = Meter.usage(await this.#meter.metrics());
    if (this.#ran !== undefined)
      this.#most = Meter.max(
        this.#most,
        Meter.times(Meter.most({}, this.#ran, after), 1 / Math.max(1, done.answers.length)),
      );
    this.#ran = after;
    this.#opened.count += done.contexts;
    this.#costliest = Math.max(
      this.#costliest,
      (this.#opened.count - first.began) / Math.max(1, done.answers.length),
    );
    Transport.why(
      "run",
      at,
      records.length,
      done.answers.length,
      done.contexts,
      done.ended?.why ?? (done.refused === undefined ? "end" : "refused"),
    );
    const ran = new Set(held.slice(0, done.answers.length).map(({ pushed }) => pushed.counter));
    for (const [k, replayed] of done.answers.entries()) {
      const record = held[k];
      if (record === undefined) break;
      ran.delete(record.pushed.counter);
      this.#learned(replayed, record.pushed);
      await this.#settled(
        record.pushed,
        replayed,
        await this.#judged(record.record, replayed, ran),
      );
    }
    await this.#heads?.unrun();
    const chain = new Chain(run.chain);
    for (const [k, record] of records.slice(0, done.answers.length).entries()) {
      chain.step(
        record,
        chain.bases(
          record,
          [...record.pushed.fields, ...Bases.beside(this.installation, record.pushed.fields)].map(
            (viewed) => ({
              ...viewed,
              row: plan.gathered.get(`${viewed.table}\u0000${viewed.rowId}`)?.row,
            }),
          ),
        ),
      );
      for (const field of plan.chained(at + k))
        plan.leaves.set(field, { value: chain.left(field), at: at + k });
    }
    for (let index = at; index < at + done.answers.length; index += 1) plan.prepared.delete(index);
    if (done.refused !== undefined) plan.prepared.clear();
    if (done.refused !== undefined) this.#carried.set(at + done.refused.at, done.refused);
    return done.answers.length - 1;
  }

  /** {@link RunsLaw}: a head whose read is the `expected` of a record its run holds before it,
   * handed without it: the run reads what that record left. */
  static #left(this: void, head: Prepared, counters: ReadonlySet<number>): Prepared {
    if (head.after === undefined || !counters.has(head.after)) return head;
    const { read: _read, ...rest } = head;
    return { ...rest, left: true };
  }

  /** A record's run that threw: taken again past a carried failure, or refused, or the end. */
  async #failed(
    error: unknown,
    at: number,
    pushed: Entry,
    shared: boolean,
    failed: NonNullable<Ran["refused"]> | undefined,
    fields: readonly { table: string; rowId: string }[],
  ): Promise<number | "cut" | "end"> {
    if (Push.unread(error)) throw error;
    if (
      error instanceof ConvexError &&
      (recordOf(error.data)?.[Transport.REFUSED] !== undefined ||
        recordOf(error.data)?.[Transport.REKEY] === true)
    )
      throw error;
    await this.#heads?.unrun();
    const unjudged = Unjudged.decode(error);
    if (unjudged !== undefined) {
      const record = this.request.records[at + unjudged.at];
      if (record === undefined || this.#unjudged.has(record.counter))
        throw hostedError("EMBEDDED_INVARIANT", "a record rendered its held rows unjudged twice");
      Transport.why("unjudged", at, unjudged.at, unjudged.rows.length);
      this.#unjudged.add(record.counter);
      if (unjudged.rows.length > 0) this.#touched.set(record.counter, unjudged.rows);
      this.#plan.prepared.clear();
      // A run's first record heads the next run, which tries the holds it rendered unjudged, so
      // the records after it writing those rows share that trial rather than each a run of its own.
      this.#bound = unjudged.at === 0 ? Number.POSITIVE_INFINITY : at + unjudged.at;
      return -1;
    }
    const untried = Untried.decode(error);
    if (untried !== undefined) {
      Transport.why("untried", at, untried);
      this.#plan.prepared.clear();
      this.#bound = at + Math.max(1, Math.floor(untried / 2));
      return -1;
    }
    const overtaken = Overtaken.decode(error);
    if (overtaken !== undefined) {
      if (at + overtaken === 0)
        throw hostedError("EMBEDDED_INVARIANT", "a call's first record overtaken");
      Transport.why("overtaken", at, overtaken);
      if (overtaken === 0) return "end";
      this.#overtaken = at + overtaken;
      this.#bound = at + overtaken;
      return -1;
    }
    const missed = Missed.decode(error);
    if (missed !== undefined) return this.#miss(at, missed);
    const failing = failed ?? Runs.failed(error);
    if (failing !== undefined && failed === undefined) {
      Transport.why("rerun", at, failing.at);
      this.#carried.set(at + failing.at, failing);
      this.#bound = at + failing.at;
      return -1;
    }
    Transport.why("error", at, shared && failing === undefined ? "shared" : "record");
    this.#plan.prepared.clear();
    const unadmitted = shared && failing === undefined ? Call.#unadmitted(error) : undefined;
    if (unadmitted !== undefined && unadmitted > pushed.counter) {
      this.#bound = at + unadmitted - pushed.counter;
      return -1;
    }
    if (unadmitted === pushed.counter) {
      await this.#refuse(pushed, Runs.limited("a record its replica already answered"));
      return 0;
    }
    const limit = failing === undefined ? await Runs.limit(this.#meter, error) : failing.limit;
    if (shared && failing === undefined && (limit === undefined || at === 0)) throw error;
    if (limit !== undefined && at > 0) {
      if (failed !== undefined) this.#fold(this.#deferred.values());
      return "cut";
    }
    const refusal = failing?.error ?? (await Runs.refusal(this.ctx, error, limit));
    if (failing === undefined && Call.#unadmitted(error) === pushed.counter) {
      await this.#refuse(pushed, refusal, await this.#gone(fields));
      return 0;
    }
    return await this.#unfiled(pushed, refusal, fields);
  }

  /** {@link RefusedLaw} */
  async #unfiled(
    pushed: Entry,
    error: Refused,
    fields: readonly { table: string; rowId: string }[],
  ): Promise<never> {
    const mismatch = recordOf(error.data);
    if (mismatch?.code === EMBEDDED_PROTOCOL_MISMATCH)
      throw new ConvexError({
        code: EMBEDDED_PROTOCOL_MISMATCH,
        expected: [CURRENT_WIRE_CONTRACT_ID],
        message: typeof mismatch.message === "string" ? mismatch.message : "",
      });
    const gone = (await this.#gone(fields)).map(({ table, rowId }) => ({ table, rowId }));
    const failed: Failed = {
      error,
      ...(gone.length === 0 ? {} : { gone }),
      ...(pushed.claims === undefined ? {} : { claims: pushed.claims }),
    };
    throw new ConvexError({ [Transport.REFUSED]: { counter: pushed.counter, failed } });
  }

  /** {@link Needed}: a record replayed alone that read rows outside those it was handed is replayed
   * again handed them too, its rolled-back replay's contexts spent. Each miss names a row the
   * record was not handed, so its replays are at most one more than the rows it reads. */
  #miss(at: number, missed: NonNullable<ReturnType<typeof Missed.decode>>): number {
    this.#opened.count += missed.contexts;
    const rows = this.#missed.get(at) ?? new Map<string, Miss>();
    const before = rows.size;
    for (const row of missed.rows) rows.set(`${row.table}\u0000${row.rowId}`, row);
    if (rows.size === before)
      throw hostedError("EMBEDDED_INVARIANT", "a record replayed alone missed a row it was handed");
    this.#missed.set(at, rows);
    Transport.why("missed", at, missed.rows.length);
    return -1;
  }

  /** {@link Needed}: every held field of `rows`, whose tails and jobs the call's records before a
   * record replayed alone left it is handed, named or not ({@link Tail}): its own rows' and its
   * read rows', never every field the call's records wrote unnamed. */
  #owned(rows: readonly { table: string; rowId: string }[]): Set<string> {
    const out = new Set<string>();
    for (const { table, rowId } of rows)
      for (const field of this.installation.kinds.get(table)?.keys() ?? [])
        out.add(Lineage.ref(table, rowId, field));
    return out;
  }

  /** {@link Needed}: the rows a record replayed alone is handed besides its own, as the call names
   * them: each its device's run read, and each its earlier replays missed. */
  #needed(at: number, pushed: Entry): Map<string, Miss> {
    const out = new Map<string, Miss>();
    for (const { table, rowId } of this.#lineages.found(pushed.reads ?? []))
      out.set(`${table}\u0000${rowId}`, { table, rowId });
    for (const [key, row] of this.#missed.get(at) ?? []) out.set(key, row);
    return out;
  }

  /** {@link Deferred}, {@link Hold}: whether the call tries the hold of `pushed`'s rows with
   * the run that carries it: its run wrote any column of a row the call tried, or a plain column of
   * one an earlier record's held write deferred ({@link Unjudged}), whose hold at the call's end
   * folds that row with every column the call's records left in it (`call_holds`,
   * `plain_apart`); or it names a held field of a row no record of the call inserts, and its run
   * rendered unjudged once, its entry says it renders, inserting a row or naming two rows'
   * collaborative fields, or that row is one the call tried. */
  #judging(pushed: Entry): boolean {
    if (this.#heads === undefined) return false;
    if (this.#touched.has(pushed.counter)) return true;
    const held = this.#unborn(pushed);
    if (held.length === 0) return false;
    if (
      this.#unjudged.has(pushed.counter) ||
      Inserts.decode(pushed.inserts).length > 0 ||
      held.some((place) => this.#tried.has(Call.#at(place)))
    )
      return true;
    return (
      new Set([...pushed.fields, ...held].map(({ table, rowId }) => Call.#at({ table, rowId })))
        .size > 1
    );
  }

  /** {@link Hold}: the trials `pushed`'s run alone makes: of the rows it tries that no run of
   * it wrote, before the run, and of those it wrote, in its replay. */
  #trials(pushed: Entry): number {
    const touched = new Set((this.#touched.get(pushed.counter) ?? []).map((row) => Call.#at(row)));
    const trying = this.#judging(pushed) ? [...this.#trying(pushed).keys()] : [];
    return Number(trying.some((key) => !touched.has(key))) + Number(touched.size > 0);
  }

  /** {@link Hold}: the rows a trial of `pushed` holds: its held fields' rows no record of the
   * call inserts, and the rows the call tried that its run wrote. */
  #trying(pushed: Entry): Map<string, Miss> {
    const rows = new Map<string, Miss>();
    for (const { table, rowId } of [
      ...this.#unborn(pushed),
      ...(this.#touched.get(pushed.counter) ?? []),
    ])
      rows.set(Call.#at({ table, rowId }), { table, rowId });
    return rows;
  }

  /** {@link Hold}: the rows the call tried that a run's trial of `trying` does not hold, which
   * a record of the run writing any column of one ends it before that record, and those a record's
   * held write deferred, which one writing a plain column of ends it so. */
  #untried(trying: ReadonlyMap<string, Miss>): { tried?: Miss[]; deferred?: Miss[] } {
    const tried = [...this.#tried].flatMap(([key, row]) => (trying.has(key) ? [] : [row]));
    const deferred = [...this.#deferred].flatMap(([key, row]) =>
      trying.has(key) || this.#tried.has(key) ? [] : [row],
    );
    return {
      ...(tried.length === 0 ? {} : { tried }),
      ...(deferred.length === 0 ? {} : { deferred }),
    };
  }

  /** {@link Hold}: of `rows`, those a record's held write deferred, which the hold at the call's
   * end folds as it folds a row the call wrote: the call ends before a record whose run met them
   * beside its deferred ops (its trial, or a run that refused it past its writes, read them
   * there), which its device sends first in its next call, its run then meeting them as Convex's
   * run meets them. */
  #fold(rows: Iterable<Miss>): void {
    for (const row of rows) {
      const key = Call.#at(row);
      if (this.#deferred.has(key)) this.#written.set(key, row);
    }
  }

  /** {@link Hold}: `pushed`'s held rows no record of the call inserts, which no trial of
   * `trying` held, as deferred: the hold at the call's end folds them. */
  #defer(pushed: Entry, trying: ReadonlyMap<string, Miss>): void {
    for (const { table, rowId } of this.#unborn(pushed)) {
      const key = Call.#at({ table, rowId });
      if (!trying.has(key) && !this.#tried.has(key)) this.#deferred.set(key, { table, rowId });
    }
  }

  /** {@link Hold}: `pushed`, run alone, whose trial did not hold: the call ends before it, its
   * hold folding the rows the trial named that an earlier record's held write deferred, so its
   * device's next call meets them as Convex's run meets them; or, as the call's first, it waits
   * ({@link #wait}) or is refused as the fold refused its rows. */
  async #unheld(
    at: number,
    pushed: Entry,
    tried: { held: boolean; refused?: Refused },
  ): Promise<number | "end"> {
    Transport.why("trial", at, "unheld");
    await this.#heads?.unrun();
    if (at > 0) {
      this.#fold(this.#touched.get(pushed.counter) ?? []);
      this.#overtaken = at;
      return "end";
    }
    if (tried.refused === undefined) return await this.#wait(pushed);
    return await this.#unfiled(pushed, tried.refused, []);
  }

  /** {@link Hold}: `pushed`, the call's first, whose rows' hold the trial did not hold and which
   * the fold refused none of its own rows: answered `held` unrun, its counter unspent, at the row
   * of the greatest backlog with the backlog of every row, and the call ends; refused
   * `EMBEDDED_INADMISSIBLE` `limitExceeded` where that backlog is not smaller than the one its last
   * `held` answer named, so the rounds end by a counted fact. */
  async #wait(pushed: Entry): Promise<number | "end"> {
    const rows = new Map(
      this.#unborn(pushed).map(({ table, rowId }) => [
        Call.#at({ table, rowId }),
        { table, rowId },
      ]),
    );
    let wait: NonNullable<RecordAnswer["wait"]> | undefined;
    let backlog = 0;
    for (const { table, rowId } of rows.values()) {
      const row = await this.#guarded.runQuery(this.installation.component.chunks.backlog, {
        table,
        rowId,
      });
      backlog += row.rows;
      if (wait === undefined || row.rows > wait.backlog)
        wait = { table, rowId, ts: row.ts, seq: row.seq, backlog: row.rows };
    }
    if (wait === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "a held record's trial named no row of its own");
    const waited = this.request.waited;
    Transport.why("held", pushed.counter, backlog, waited?.rows ?? -1);
    if (waited?.counter === pushed.counter && backlog >= waited.rows)
      return await this.#unfiled(
        pushed,
        Runs.limited(
          `its held rows' backlog of ${backlog} rows did not shrink below ${waited.rows} since it was held`,
        ),
        [],
      );
    this.#answer({
      outcome: "held",
      readyThrough: this.#through ?? -1,
      rows: [],
      wait: { ...wait, backlog },
    });
    return "end";
  }

  /** {@link Born}: `pushed`'s held entries of rows no record of the call inserts. */
  #unborn(pushed: Entry): NonNullable<Entry["held"]> {
    return (pushed.held ?? []).filter((place) => !this.#inserted.has(Call.#at(place)));
  }

  /** {@link Born}: `pushed` names held fields, each of a row a record of the call inserts, which
   * hold nothing, so its run renders them unjudged. */
  #fresh(pushed: Entry): boolean {
    return (pushed.held ?? []).length > 0 && this.#unborn(pushed).length === 0;
  }

  /** {@link Cut}: the held fields the call's records logged so far, which a record's run writing
   * one through the hosted path ends the call before. */
  get #logs(): { holds?: string[] } {
    const holds = this.#heads?.logs ?? [];
    return holds.length === 0 ? {} : { holds };
  }

  async #finish(): Promise<BatchAnswer> {
    const { request } = this;
    const logging = this.#marks.now();
    const landed = [
      ...this.#bare.values(),
      ...((await this.#heads?.log(this.#identity, this.#born.size > 0 ? this.#births : {})) ?? []),
    ];
    this.#marks.add("log", logging);
    if (this.#born.size > 0) {
      if (this.#ran !== undefined)
        this.#most = Meter.most(this.#most, this.#ran, await this.#meter.used());
      this.#ran = undefined;
      this.#most = Meter.plus(this.#most, Meter.times(this.#reserve, 1 / this.#answers.length));
    }
    const left =
      LIMITS.pushContexts -
      this.#opened.count -
      LIMITS.settleContexts -
      Math.ceil(this.#born.size / LIMITS.arrayItems);
    const room = this.#cut
      ? 0
      : Math.min(
          await Call.#room(
            this.#meter,
            this.#most,
            this.#ran,
            Meter.plus(this.#reserve, this.#hold),
            this.#lookedMost,
            this.#result,
          ),
          this.#costliest === 0
            ? LIMITS.arrayItems
            : Math.max(1, Math.floor(left / this.#costliest)),
        );
    if (this.#born.size > 0) await this.#birth();
    this.#marks.add("call", this.#calling);
    this.#marks.line(
      "call",
      request.records.length,
      this.#answers.length,
      this.#opened.count,
      this.#formed,
      room,
      this.#cut ? "cut" : "end",
    );
    const counters = [...(request.asked ?? []), ...request.records].map(({ counter }) => counter);
    const trace = await this.#trace();
    if (request.carried === true)
      return {
        answers: this.#answers.map(({ outcome, readyThrough }, at) =>
          encodeAnswer({ outcome, readyThrough, rows: [] }, counters[at]),
        ),
        room,
        trace,
      };
    return {
      answers: this.#answers.map((answer, at) => encodeAnswer(answer, counters[at])),
      room,
      ...(landed.length === 0 ? {} : { chunks: Paged.encode(landed) }),
      trace,
    };
  }

  /** {@link Hosted} */
  async #trace(): Promise<BatchAnswer["trace"]> {
    const metrics = await this.#meter.metrics();
    return {
      segments: this.#marks.spent,
      read: metrics.documentsRead.used,
      written: metrics.documentsWritten.used,
      contexts: this.#opened.count,
    };
  }

  #answer(held: RecordAnswer): void {
    const bytes = DocumentSize.value(encodeAnswer(held, undefined));
    this.#result.bytes += bytes;
    this.#result.largest = Math.max(this.#result.largest, bytes);
    this.#answers.push(held);
    for (const { field, digest, own } of Paged.decode(held.bare ?? [])) {
      if (this.#bare.has(field)) continue;
      const landed: Landed = {
        field,
        chunks: { kind: "unstarted", row: { digest }, ...(own === undefined ? {} : { own }) },
      };
      this.#bare.set(field, landed);
      this.#result.bytes += DocumentSize.value(landed);
    }
  }

  /** The record as its settle or its receipt's answer claims it, its arguments bound by the call
   * when `lookup` says so. */
  async #claimed(pushed: Entry, lookup = true) {
    const { request } = this;
    const raw = recordOf(pushed.args) ?? {};
    const args = lookup ? await this.#lineages.bind(raw) : raw;
    return {
      writer: this.#writer,
      ...(this.#identity === undefined ? {} : { identity: this.#identity }),
      root: request.replicaRoot,
      envelope: Envelopes.of(request.replicaId, this.contractId, {
        ...pushed,
        args,
      }),
      clock: pushed.clock,
      minted: pushed.minted,
      ...(request.from === undefined ? {} : { from: request.from }),
      rows: Claim.rows(pushed),
      ...Claim.keep(pushed),
      acked: request.acked,
      epoch: request.epoch,
    };
  }

  /** {@link Resend}: the call's records from `at` its replica's admission row already answered,
   * answered in one component call while the call's result has room for them: how many past `at`. */
  async #resent(at: number): Promise<number> {
    const resent: Entry[] = [];
    for (const pushed of this.request.records.slice(at)) {
      if (this.#through === undefined || pushed.counter > this.#through) break;
      resent.push(pushed);
    }
    const admission = this.#admission;
    if (admission === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "a resent record its call read no admission row for");
    const records = [];
    for (const pushed of resent) records.push(await this.#claimed(pushed));
    const answers = await this.#guarded.runMutation(this.installation.component.fields.resent, {
      records,
      admission,
    });
    let answered = 0;
    for (const [each, told] of answers.entries()) {
      if (answered > 0 && this.#result.bytes + this.#result.largest > LIMITS.functionResultBytes) {
        this.#cut = true;
        break;
      }
      this.#answer({ ...told, rows: [] });
      answered += 1;
      if (Outcome.cuts(told.outcome, { kind: "pushed" })) {
        this.#reclaimed = Math.max(this.#reclaimed ?? told.readyThrough, told.readyThrough);
        break;
      }
      const counter = resent[each]?.counter;
      if (counter !== undefined && told.held?.each.includes(LETTER.reminted) === true) {
        this.#reclaimed = counter;
        break;
      }
    }
    return answered - 1;
  }

  async #refuse(
    pushed: Entry,
    error: Refused,
    gone: Dropped[] = [],
    lookup = true,
    held?: readonly HeldAnswer[],
  ): Promise<void> {
    const claims = pushed.claims ?? pushed.failed?.claims;
    const { admitted, admission, ...refused } = await this.#guarded.runMutation(
      this.installation.component.fields.refuse,
      {
        ...(await this.#claimed(pushed, lookup)),
        error,
        gone,
        ...(claims === undefined ? {} : { claims }),
        ...(held === undefined ? {} : { held: Judged.encode(held) }),
        ...(this.#admission === undefined ? {} : { admission: this.#admission }),
      },
    );
    this.#admission = admission;
    this.#answer({ ...refused, rows: [] });
    if (admitted) return;
    if (refused.outcome === Call.#unbound().outcome) this.#unbounded = true;
    this.#through = Math.max(this.#through ?? refused.readyThrough, refused.readyThrough);
    if (Outcome.cuts(refused.outcome, { kind: "pushed" }))
      this.#reclaimed = Math.max(this.#reclaimed ?? refused.readyThrough, refused.readyThrough);
  }

  /** {@link Push.reject}: the receipt of a record a held field refused. */
  #rejected(record: Entry): ReturnType<Push["reject"]> {
    if (this.#heads === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "a held record refused with no held fields");
    return this.#heads.reject(record);
  }

  async #before(
    place: Place,
    rows: Map<string, Promise<GenericDocument | null>>,
  ): Promise<Value | undefined> {
    const { table, rowId } = this.#hosted(place);
    const at = Call.#at({ table, rowId });
    if (!this.#written.has(at)) return undefined;
    let row = rows.get(at);
    if (row === undefined) {
      const id = this.ctx.db.normalizeId(table, rowId);
      row = id === null ? Promise.resolve(null) : this.ctx.db.get(table, id);
      rows.set(at, row);
    }
    const value: Value | undefined = (await row)?.[place.name];
    return value;
  }

  /** {@link Viewed}: whether `pushed`, `fields` its fields bound, names a held field the call's
   * check left unread, so it ends the call at its boundary and runs first in the next. */
  async #unviewed(
    pushed: Entry,
    fields: readonly { table: string; rowId: string }[],
  ): Promise<boolean> {
    const heads = this.#heads;
    if (heads === undefined) return false;
    const held = pushed.held === undefined ? [] : await this.#lineages.bindFields(pushed.held);
    return heads.unviewed(
      new Set(held.map(({ field }) => field)),
      new Set(
        [
          ...fields,
          ...held,
          ...this.#lineages.found([...(pushed.reads ?? []), ...(pushed.unfolded ?? [])]),
        ].map(({ table, rowId }) => `${table}\u0000${rowId}`),
      ),
    );
  }

  /** The record prepared, and what it reads of each held field it does not name of the rows it
   * names, `fields` its fields bound: every one where its replay begins a run (`whole`), past that
   * what moved ({@link Push.reads}); `reserve`, what the record holds back past its handler, which
   * the call's check of the fields of the records after it leaves with the line ({@link Viewed});
   * `checked`, what it holds back past its own fields' check, which that check runs under. */
  async #holding(
    pushed: Entry,
    whole: boolean,
    fields: readonly { table: string; rowId: string }[],
    reserve: Partial<Usage>,
    need?: ReadonlySet<string>,
    checked?: Partial<Usage>,
  ): Promise<{ record: Entry; preparing?: Preparation; stood?: Stood[] }> {
    const heads = this.#heads;
    if (heads === undefined) return { record: pushed };
    const read = new Map<string, Promise<GenericDocument | null>>();
    const before = (place: Place): Promise<Value | undefined> => this.#before(place, read);
    const held = pushed.held === undefined ? [] : await this.#lineages.bindFields(pushed.held);
    const at = ({ table, rowId }: { table: string; rowId: string }): string =>
      `${table}\u0000${rowId}`;
    const stood = await heads.reads(
      pushed.counter,
      new Set(held.map(({ field }) => field)),
      whole,
      new Set([...fields, ...held].map(at)),
      before,
      need,
      new Set(this.#lineages.found([...(pushed.reads ?? []), ...(pushed.unfolded ?? [])]).map(at)),
      new Set((pushed.unfolded ?? []).map(({ field }) => field)),
      Meter.plus(reserve, Call.#LATER),
      checked,
    );
    if (pushed.held === undefined) return { record: pushed, stood };
    const record = { ...pushed, held };
    return {
      record,
      stood,
      preparing: await heads.prepare(record, before, (id) => this.#lineages.spelled(id)),
    };
  }

  async #judged(
    record: Entry,
    replayed: Replayed,
    ran: ReadonlySet<number> = new Set(),
  ): Promise<HeldAnswer[] | undefined> {
    this.#heads?.written(
      replayed.written,
      new Set(
        (replayed.heads ?? []).flatMap(({ table, rowId, name, seat }) =>
          seat === undefined ? [] : [`${table}\u0000${rowId}\u0000${name}`],
        ),
      ),
    );
    if (this.#heads === undefined || record.held === undefined) return undefined;
    const heads = new Map(
      (replayed.heads ?? []).map(
        (entry) => [`${entry.table}\u0000${entry.rowId}\u0000${entry.name}`, entry] as const,
      ),
    );
    return await this.#heads.judge(
      record,
      (place) => {
        const { table, rowId } = this.#hosted(place);
        return heads.get(`${table}\u0000${rowId}\u0000${place.name}`);
      },
      (id) => this.#lineages.spelled(id),
      ran,
    );
  }

  /** {@link Born}: `row` by the id the deployment holds it under: a row a record of the call
   * inserted, which its held entries name by the id its replica minted, by the one its insert
   * answered. */
  #hosted(row: { table: string; rowId: string }): { table: string; rowId: string } {
    return this.#lineages.found([row])[0] ?? row;
  }

  static #at(this: void, { table, rowId }: { table: string; rowId: string }): string {
    return `${table}\u0000${rowId}`;
  }

  async #settled(pushed: Entry, replayed: Replayed, held?: readonly HeldAnswer[]): Promise<void> {
    const {
      heads: _heads,
      written: wrote,
      tails: read,
      woken: moved,
      born: started,
      named: _named,
      numbers: _numbers,
      unmetered: _unmetered,
      contexts: _contexts,
      hosted: _hosted,
      admission,
      ...replied
    } = replayed;
    this.#admission = admission;
    const named =
      pushed.fields.length === 0 ? [] : Call.#refs(await this.#lineages.bindFields(pushed.fields));
    for (const row of wrote) this.#written.set(`${row.table}\u0000${row.rowId}`, row);
    if (this.#inserted.size > 0)
      for (const { table, localId } of Inserts.decode(pushed.inserts))
        if (this.#inserted.has(Call.#at({ table, rowId: localId })))
          this.#inserted.add(Call.#at(this.#hosted({ table, rowId: localId })));
    for (const { field, tail } of read)
      this.#tails.set(field, (this.#tails.get(field) ?? new Handed()).merge(tail));
    for (const { field, job } of moved) this.#woken.set(field, job);
    for (const { field, kind } of started) this.#born.set(field, kind);
    const holds = this.#held(pushed, true, false, 0);
    for (const { field, table, rowId } of pushed.held ?? []) {
      this.#logged.fields.add(field);
      this.#logged.rows.add(`${table}\u0000${rowId}`);
    }
    if ([...named, ...started.map(({ field }) => field)].some((field) => this.#born.has(field))) {
      this.#births = Meter.plus(this.#births, this.#folding(pushed));
      this.#folds = Meter.plus(this.#folds, Meter.plus(this.#folding(pushed), holds));
    } else this.#folds = Meter.plus(this.#folds, holds);
    // {@link Replay}: where what the records ran leaves less than the log the call holds back, it
    // refuses typed, writing nothing, rather than cross a limit in its log untyped.
    Meter.held(await this.#meter.metrics(), this.#reserve);
    const digested = {
      ...replied,
      ...this.#digested(pushed, replied, replayed.effects?.inserts ?? ""),
    };
    this.#answer(
      held === undefined || held.length === 0
        ? digested
        : { ...digested, held: Judged.encode(held) },
    );
  }

  /**
   * {@link Answered}: `answered`'s rows that came back whole, named again by the id their device
   * minted for each row this call's records inserted so far, as its images hold it until its
   * answer binds it.
   */
  #digested(
    pushed: Entry,
    answered: Pick<RecordAnswer, "rows" | "same">,
    effects: string,
  ): Pick<RecordAnswer, "rows" | "same"> {
    if (answered.rows.every((change) => "at" in change)) return answered;
    const minted = this.#minted;
    if (minted.size === 0) return answered;
    const taken = new Map<string, number>();
    for (const { id, ordinal } of Inserts.taken(pushed.inserts, effects)) taken.set(id, ordinal);
    const digests = new Digests(pushed.rows, minted, pushed.randomSeed, taken);
    digests.claim([
      ...Same.decode(answered.same ?? []),
      ...answered.rows.flatMap((change) => ("at" in change ? [change.at] : [])),
    ]);
    const rows: RecordAnswer["rows"] = [];
    for (const change of answered.rows) {
      const named =
        "at" in change
          ? change
          : digests.change(
              this.installation,
              change.table,
              change.rowId,
              change.fields ?? null,
              taken.has(change.rowId),
            );
      if (named !== undefined) rows.push(named);
    }
    if (digests.places.length === 0)
      return answered.same === undefined ? { rows } : { rows, same: answered.same };
    return { rows, same: Same.encode([...Same.decode(answered.same ?? []), ...digests.places]) };
  }

  /** What a record's replay learned, and the rows its inserts took, which its answer names by its
   * effects alone (`Inserts.taken`) and {@link #take} takes in once a read asks. */
  #learned({ unmetered: snapshot, named: known, numbers, effects }: Replayed, pushed: Entry): void {
    this.#unmetered = Meter.more(this.#unmetered, snapshot);
    this.#lineages.hand(known, numbers);
    this.#taking.push({ inserts: pushed.inserts, taken: effects?.inserts ?? "" });
  }

  #counted(began: number, replayed: Replayed, pushed: Entry): void {
    this.#opened.count += replayed.contexts;
    this.#costliest = Math.max(this.#costliest, this.#opened.count - began);
    this.#learned(replayed, pushed);
  }

  /** {@link Born} */
  async #birth(): Promise<void> {
    const { fields } = this.installation.component;
    const all = [...this.#born].map(([field, kind]) => ({ field, kind }));
    try {
      for (let at = 0; at < all.length; at += LIMITS.arrayItems)
        await this.#guarded.runMutation(
          fields.born,
          { fields: all.slice(at, at + LIMITS.arrayItems) },
          {
            transactionLimits: await this.#meter.residual(Meter.SETTLE),
          },
        );
    } catch (error) {
      throw (await this.#meter.refuse(error)) ?? error;
    }
  }

  /** {@link Carried}, {@link Snapshot} */
  static async #room(
    meter: Meter,
    most: Partial<Usage>,
    ran: Usage | undefined,
    held: Partial<Usage>,
    looked: Partial<Usage>,
    result: { readonly bytes: number; readonly largest: number },
  ): Promise<number> {
    const metrics = await meter.metrics();
    const each = ran === undefined ? most : Meter.most(most, ran, Meter.usage(metrics));
    const line = Meter.plus(Call.#LATER, held);
    const need = Meter.max(Meter.plus(line, looked), Meter.plus(line, each));
    if (Meter.short(metrics, need) !== undefined) return 0;
    const answered =
      result.largest === 0
        ? Number.POSITIVE_INFINITY
        : Math.floor((LIMITS.functionResultBytes - result.bytes) / result.largest);
    return Math.max(0, Math.min(LIMITS.arrayItems, answered, Meter.many(metrics, each, need) + 1));
  }

  /** {@link Collected}, {@link Snapshot}, {@link Room} */
  async #gone(fields: readonly { table: string; rowId: string }[]): Promise<Dropped[]> {
    const { kinds } = this.installation;
    const unwritten = [
      ...new Map(fields.map((row) => [`${row.table}\u0000${row.rowId}`, row])),
    ].flatMap(([key, row]) => (this.#written.has(key) ? [] : [row]));
    if (unwritten.length === 0) return [];
    const standing = await Settle.stand(this.#guarded, unwritten);
    return unwritten
      .filter((_, at) => standing[at] !== true)
      .map(({ table, rowId }) => ({
        table,
        rowId,
        fields: [...(kinds.get(table)?.keys() ?? [])].map((named) =>
          Lineage.ref(table, rowId, named),
        ),
      }));
  }

  /** What settling `pushed` refused reads of the rows its fields name ({@link Meter.gone}). */
  /** {@link Meter.admits}: none once a settle answered, the call holding the row ({@link HeldLaw}). */
  get #admits(): Partial<Usage> {
    return this.#admission === undefined ? Meter.admits(this.request.epoch === null) : {};
  }

  /** {@link Replay}: what the call holds back for its log and hold of the held fields its records
   * ran so far, their rows' bytes as {@link Push.hold} holds them. */
  get #reserve(): Partial<Usage> {
    return Meter.plus(this.#folds, { bytesRead: this.#heads?.hold ?? 0 });
  }

  static #stands(this: void, pushed: Entry): Partial<Usage> {
    return Meter.gone(pushed.fields.length > 0);
  }

  /** {@link Replay}: what `pushed`'s held fields add to the call's log and hold, those of its
   * fields and rows no record the call ran before held, a started one's hold writing no start and
   * reading what its start wrote ({@link Meter.RESUMED}); and
   * the documents each of its fields' holds writes past what the call's records before it were
   * predicted to leave them holding. Those of a row it inserts read nothing ({@link Born}). Its
   * rows' bytes read are the most before it `ran`, and after, those {@link Push.hold} holds. */
  #holds(pushed: Entry, ran = false): Partial<Usage> {
    const { read, born, once } = this.#terms(pushed, ran);
    return Meter.chunks(read, born, once);
  }

  /** {@link Replay}: {@link #holds} with its once term as the calls that spend it, each its
   * module's context as the build counted it ({@link Guarded}) in place of `heldIndexRanges`: the
   * call's check where `checks` (the settle module's `checking` and the `chunks` module's view,
   * {@link Viewed}), each of `trials` trials and the hold and log (the `chunks` module's `hold` and
   * `log`), and what they read of the writer once (`#WRITER`). The fields' and rows' terms
   * stand, for what the check reads the hold reads again unspent. */
  #held(pushed: Entry, ran: boolean, checks: boolean, trials: number): Partial<Usage> {
    const { read, born, once } = this.#terms(pushed, ran);
    const spent = Meter.chunks(read, born, once);
    if (!once || read.fields + born.fields === 0) return spent;
    const { loads, component } = this.installation;
    const { chunks } = component;
    const calls = Meter.plus(
      Meter.plus(
        checks ? Meter.plus(loads.of(Folds.CHECK), loads.of(chunks.view)) : {},
        Meter.plus(Meter.times(loads.of(chunks.tried), trials), loads.of(chunks.hold)),
      ),
      loads.of(chunks.log),
    );
    return Meter.plus(Meter.plus(spent, calls), {
      databaseQueries: Call.#WRITER - LIMITS.heldIndexRanges,
    });
  }

  /** {@link Viewed}: of {@link #holds}, what the call's check of `pushed`'s held fields reads in
   * its transaction ({@link Meter.checks}). */
  #checks(pushed: Entry): Partial<Usage> {
    return Meter.checks(this.#terms(pushed).read);
  }

  #terms(pushed: Entry, ran = false): Terms {
    return (
      this.#steps(pushed, ran).at(-1) ?? { ...Call.#NONE, once: this.#logged.fields.size === 0 }
    );
  }

  static readonly #NONE: Terms = {
    read: {
      fields: 0,
      rows: 0,
      bytes: 0,
      started: { fields: 0, keyed: 0, rows: 0 },
    },
    born: { fields: 0, rows: 0 },
    once: true,
  };

  /** {@link #terms} of `pushed`'s held fields up to and including each of them, in its order. */
  #steps(pushed: Entry, ran: boolean): Terms[] {
    const inserted = new Set(
      pushed.held === undefined || pushed.held.length === 0
        ? []
        : Inserts.decode(pushed.inserts).map(({ table, localId }) => `${table}\u0000${localId}`),
    );
    const read = { fields: new Set<string>(), rows: new Set<string>() };
    const born = { fields: new Set<string>(), rows: new Set<string>() };
    const started = { fields: 0, keyed: 0, rows: new Set<string>() };
    const once = this.#logged.fields.size === 0;
    let bytes = 0;
    const steps: Terms[] = [];
    for (const { field, table, rowId, name } of pushed.held ?? []) {
      const row = `${table}\u0000${rowId}`;
      const counted = inserted.has(row) ? born : read;
      const fresh = !this.#logged.fields.has(field) && !counted.fields.has(field);
      if (fresh) counted.fields.add(field);
      const woke = !this.#logged.rows.has(row) && !counted.rows.has(row);
      if (!this.#logged.rows.has(row)) counted.rows.add(row);
      if (counted === read) {
        const size = ran ? 0 : (this.#heads?.held(field)?.bytes ?? 0);
        bytes += (woke ? size : 0) + (fresh ? size : 0);
        if (fresh && this.#heads?.held(field)?.started === true) {
          started.fields += 1;
          const kind = this.installation.kinds.get(table)?.get(name);
          if (kind !== undefined && Fold.content(kind) === "keyed") started.keyed += 1;
          if (read.rows.has(row)) started.rows.add(row);
        }
      }
      steps.push({
        read: {
          fields: read.fields.size,
          rows: read.rows.size,
          bytes,
          started: { fields: started.fields, keyed: started.keyed, rows: started.rows.size },
        },
        born: { fields: born.fields.size, rows: born.rows.size },
        once,
      });
    }
    return steps;
  }

  /**
   * {@link Replay}: what each of `pushed`'s held fields adds to its hold as it starts the field
   * where the call's check read it unstarted ({@link Meter.STARTS}), which the device's meter
   * charges as its record writes the field and its handler's metrics show spent as its run writes
   * it, never before, for neither port knows which fields a run will write.
   */
  #shown(pushed: Entry): { shown?: Partial<Usage>[] } {
    if (pushed.held === undefined || pushed.held.length === 0) return {};
    let before = 0;
    return {
      shown: this.#steps(pushed, false).map(({ read }) => {
        const after = read.fields - read.started.fields;
        const part = { databaseQueries: (after - before) * Meter.STARTS };
        before = after;
        return part;
      }),
    };
  }

  /** {@link Snapshot}: of the rows the call wrote, those `rows` names, the only ones a replay
   * asks whether the call wrote, so each replay carries what its records name, not every row the
   * call's records before it wrote. */
  #wrote(rows: readonly { table: string; rowId: string }[]): { table: string; rowId: string }[] {
    const out = new Map<string, { table: string; rowId: string }>();
    for (const { table, rowId } of rows) {
      const key = `${table}\u0000${rowId}`;
      const row = this.#written.get(key);
      if (row !== undefined) out.set(key, row);
    }
    return [...out.values()];
  }

  /** What `pushed` holds back past its handler: the fold of its fields' rows ({@link Born}) and
   * the log and hold of its held fields ({@link Replay}). */
  #rows(pushed: Entry): Partial<Usage> {
    return Meter.plus(this.#folding(pushed), this.#holds(pushed));
  }

  #folding(pushed: Entry): Partial<Usage> {
    return Meter.born(
      pushed.fields.length,
      pushed.fields.reduce((sum, { table, field }) => {
        const kind = this.installation.kinds.get(table)?.get(field);
        return sum + (kind === undefined ? 0 : Schema.containers(kind));
      }, 0),
      pushed.fields.reduce((bytes, { row }) => bytes + row.byteLength, 0),
    );
  }

  /** The counter of a shared run's record its replica's admission row answered ({@link Admitted}). */
  static #unadmitted(this: void, error: unknown): number | undefined {
    const data = error instanceof ConvexError ? recordOf(error.data) : undefined;
    return data?.code === "EMBEDDED_INVALID_ARGUMENT" && typeof data.unadmitted === "number"
      ? data.unadmitted
      : undefined;
  }

  /** {@link Tail} */
  static #refs(
    this: void,
    fields: readonly { table: string; rowId: string; field: string }[],
  ): Set<string> {
    return new Set(fields.map(({ table, rowId, field }) => Lineage.ref(table, rowId, field)));
  }

  /** {@link Stub}, {@link Untyped}: what a record is refused unrun with, sent as its oversize
   * entry or its stub, or naming a row not of its table, which goes as its stub; none for a record
   * its handler takes. */
  static #unrun(this: void, pushed: Entry, stray: string | undefined): Refused | undefined {
    const row =
      stray === undefined
        ? undefined
        : `Embedded field row ${stray} is not an id of its replicated table.`;
    const oversize =
      pushed.oversize === undefined ? undefined : Limit.arguments(PUSH, pushed.oversize);
    const failed = pushed.failed?.error;
    return (
      Call.#refused({ kind: "oversize" }, oversize) ??
      (failed === undefined
        ? undefined
        : Call.#refused(
            {
              kind: "stub",
              refusal: failed.code === "EMBEDDED_REJECTED" ? "rejected" : "limitExceeded",
            },
            failed.reason ?? "",
            failed.data,
          )) ??
      Call.#refused({ kind: "stub", refusal: "rejected" }, row)
    );
  }

  static #refused(
    this: void,
    entry: Exclude<OutcomeEntry, { kind: "pushed" | "asked" }>,
    reason: string | undefined,
    data?: unknown,
  ): Refused | undefined {
    if (reason === undefined) return undefined;
    switch (Outcome.refusal(entry)) {
      case "rejected":
        return {
          code: "EMBEDDED_REJECTED",
          reason: Runs.bounded(reason),
          ...(data === undefined ? {} : { data }),
        };
      case "limitExceeded":
        return Runs.limited(reason);
    }
  }

  /** {@link Partitioned} */
  static #unbound(this: void): RecordAnswer {
    return { outcome: Outcome.told({ kind: "unbound" }), readyThrough: -1, rows: [] };
  }

  /** A record's answer as its replicated mutation returned it. */
  static #replayed(this: void, crossed: unknown): Replayed {
    const answered = recordOf(Crossed.decode(transportedValidator(), crossed));
    if (typeof answered?.outcome !== "string" || !Array.isArray(answered.rows))
      throw hostedError(
        "EMBEDDED_INVARIANT",
        "An Embedded mutation transport answered a replay with no record answer.",
      );
    // The transport's own return, which this deployment's own code built as its type states.
    return answered as Replayed;
  }

  /** `Held::carry` names each writer once, and a writer is a replica's. */
  static #members(this: void, members: readonly string[]): void {
    if (new Set(members).size !== members.length)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "a push's held members repeat a writer");
    if (members.some((member) => ReplicaWriter.decode(member) === undefined))
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "a push's held member is no replica's writer");
  }
}
