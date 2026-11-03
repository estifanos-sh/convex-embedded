import { ConvexError, v, type Infer, type Value } from "convex/values";
import {
  mutationGeneric,
  type GenericDataModel,
  type GenericMutationCtx,
  type RegisteredMutation,
} from "convex/server";

import { ReplicaId } from "../component/replicas";
import { Meter } from "../component/meter";
import {
  type Answered,
  epochValidator,
  type LinkedRead,
  type PinAnswer,
  type Read,
  type Refused,
  stood,
} from "../component/sequenced/answers";
import { Fieldwise } from "../component/sequenced/fieldwise";
import { Links } from "../component/sequenced/links";
import { runValidator, shownValidator } from "../component/sequenced/shown";
import { WIRE_REASON_CHARS } from "../contract/generated";
import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY, currentRuntime } from "../contract/wire";
import { unbase64 } from "../lib/base64";
import { Hex } from "../lib/digest";
import { hostedError, redacted } from "../lib/error";
import { Limit, type Usage } from "../lib/limit";
import { LIMITS } from "../lib/limits";
import { DocumentSize } from "../lib/size";
import { record as recordOf } from "../lib/record";
import { Writer } from "../sequence/id";
import { decodeRecord, type Record as Authored } from "../sequence/op";
import {
  type Batch,
  type BatchAnswer,
  batchAnswerValidator,
  type Forwarded,
  forwardedValidator,
  batchValidator,
  Envelopes,
  type RecordAnswer,
  type Replayed,
  runtimeRequestValidator,
} from "./batch";
import { Detach } from "./detach";
import { Heads } from "./heads";
import { Identities } from "./identities";
import { Lineages } from "./lineage";
import type { Named } from "../component/sequenced/lineage";
import type { Installation } from "./installation";
import { assertReplicated } from "./query";
import { Transport } from "./transport";
import type { Install } from "../../../../docs/spec/fields/feeds.yaml";
import type { Opened } from "../../../../docs/spec/fields/pins.yaml";
import type { Refused as Reclaimed } from "../../../../docs/spec/sync/reclaim.yaml";
import type { Begin, Pushed } from "../../../../docs/spec/sync/reset.md";
import type { Cursor } from "../../../../docs/spec/fields/cost.yaml";
import type { Admitted, Run } from "../../../../docs/spec/mutations/replay.yaml";
import type { Forward } from "../../../../docs/spec/sync/push.yaml";
import type { Elsewhere } from "../../../../docs/spec/sync/drift.yaml";
import type { Partitioned } from "../../../../docs/spec/mutations/admission.yaml";
import type { Line, Whole } from "../../../../docs/spec/runtime/limits/transactions.yaml";

/**
 * What `embedded:push` takes: a batch, an upload and its landing, a snapshot's `open` and `close`
 * ({@link Install}), a reset ({@link Begin}), and a forwarded call ({@link Forward}).
 */
const pushRequestValidator = v.union(
  batchValidator,
  v.object({
    kind: v.literal("upload"),
    replicaId: v.string(),
    localStorageId: v.string(),
    sha256: v.string(),
    size: v.number(),
    runtime: runtimeRequestValidator,
    epoch: epochValidator,
  }),
  v.object({
    kind: v.literal("uploaded"),
    replicaId: v.string(),
    localStorageId: v.string(),
    storageId: v.string(),
    runtime: runtimeRequestValidator,
    epoch: epochValidator,
  }),
  // Snapshots of fields: `open` pins each field's head under a hold for the device whose records
  // `pending` are still in flight, and `close` releases each once installed; each answers its
  // fields in order, as many as the transaction holds room for.
  v.object({
    kind: v.literal("open"),
    deployment: v.string(),
    replicaId: v.string(),
    runtime: runtimeRequestValidator,
    epoch: epochValidator,
    fields: v.array(
      v.object({
        field: v.string(),
        pending: v.array(runValidator),
        seq: v.number(),
        cap: v.optional(v.string()),
        pin: v.optional(v.literal(true)),
      }),
    ),
  }),
  v.object({
    kind: v.literal("close"),
    runtime: runtimeRequestValidator,
    epoch: epochValidator,
    holds: v.array(v.object({ hold: v.string(), cap: v.optional(v.string()) })),
  }),
  v.object({ kind: v.literal("reset"), runtime: runtimeRequestValidator }),
  v.object({
    kind: v.literal("forward"),
    replicaId: v.string(),
    replicaRoot: v.string(),
    runtime: runtimeRequestValidator,
    functionName: v.string(),
    args: v.any(),
    shown: v.array(v.string()),
  }),
);

const uploadAnswerValidator = v.union(
  v.object({ uploadUrl: v.string() }),
  v.object({ storageId: v.string() }),
);
type UploadAnswer = Infer<typeof uploadAnswerValidator>;

const openedValidator = v.object({
  hold: v.optional(v.string()),
  pinned: v.optional(v.number()),
  ...shownValidator.fields,
});

const openedAnswerValidator = v.object({
  opened: v.array(v.union(openedValidator, Fieldwise.refusedValidator)),
});
const closedAnswerValidator = v.object({
  closed: v.array(v.union(v.null(), Fieldwise.refusedValidator)),
});

type Request = Infer<typeof pushRequestValidator>;

/**
 * One segment of a call's records read ahead: from where, each one's admission, and their reads;
 * or the Convex limit its admission alone crossed, which ends the call there.
 */
interface Prepared {
  readonly from: number;
  readonly answers: readonly (Answered | null)[];
  readonly reads: readonly LinkedRead[];
  /** Each record's `B` reads by their stored pages, by its `bases` (`sequencer.prepare`). */
  readonly pages: readonly (readonly number[])[];
  readonly crossed?: string;
  /** What the admission of the segment's first record alone threw: its record is refused. */
  readonly failed?: unknown;
  /** Each admitted record refused before its run (`sequencer.prepare`), by its place from `from`. */
  readonly refused: readonly { readonly at: number; readonly error: Refused }[];
}

/** A refused record's answer, and whether its replica's admission row admitted it. */
interface Settled {
  readonly answer: RecordAnswer;
  readonly admitted: boolean;
}

/** The endpoint as Convex names it in a refusal of its arguments. */
const PUSH = "embedded:push";
type Ctx = GenericMutationCtx<GenericDataModel>;

/**
 * The hosted endpoint a client pushes through: a device's batch of records, each run in a
 * subtransaction of its own; the reservation and binding of each file a replica uploads; and the
 * opening and closing of a field's snapshot.
 */
export class Push {
  /**
   * What a call holds back once its first record ran: a refusal's reserve below the line at which
   * Convex warns of a transaction near its limits ({@link Meter.LINE}).
   */
  static readonly #LATER: Partial<Usage> = Meter.plus(Meter.SETTLE, Meter.LINE);

  readonly mutation: RegisteredMutation<
    "public",
    { request: Request },
    Promise<
      | BatchAnswer
      | UploadAnswer
      | Infer<typeof openedAnswerValidator>
      | Infer<typeof closedAnswerValidator>
      | Forwarded
      | null
    >
  >;

  constructor(private readonly installation: Installation) {
    this.mutation = mutationGeneric({
      args: { request: pushRequestValidator },
      returns: v.union(
        batchAnswerValidator,
        uploadAnswerValidator,
        openedAnswerValidator,
        closedAnswerValidator,
        forwardedValidator,
        v.null(),
      ),
      handler: async (ctx, { request }) => {
        switch (request.kind) {
          case "batch":
            return await this.batch(ctx, request);
          case "upload":
          case "uploaded":
            return await this.upload(ctx, request);
          case "open":
            return await this.open(ctx, request);
          case "close":
            return await this.close(ctx, request);
          case "forward":
            return await this.forward(ctx, request);
          case "reset":
            currentRuntime(request.runtime);
            await ctx.runMutation(this.installation.component.contracts.reset, {
              ...(await this.installation.search.handed()),
              declared: [...this.installation.kinds].flatMap(([table, fields]) =>
                [...fields].map(([field, kind]) => ({
                  table,
                  field,
                  kind,
                  searched: this.installation.searched.get(table)?.has(field) === true,
                })),
              ),
            });
            return null;
        }
      },
    });
  }

  /**
   * A device's batch ({@link Run}): each record runs its replicated mutation once, on the data the
   * records before it left, in a nested `ctx.runMutation` of its own, so it applies or is refused
   * alone and the batch commits as if the records ran back to back. Each record is admitted in its
   * settle, which reads the epoch the push names ({@link Pushed}) and its replica's admission row
   * ({@link Admitted}): one the row does not admit (a receipt, an acknowledged, out-of-order or
   * clock-refused counter) has its run rolled back and is answered from the row. A segment of
   * records naming a collaborative field reads ahead in one call the `B` of every field each reads,
   * as it stands once the records before it merged; past a record that was not admitted, it reads
   * the admission of the rest ahead too, answering each that does not run. A handler that throws
   * settles its record rejected, which still spends its counter. Each record runs under what the
   * transaction has left less a refusal's reserve
   * (`Meter.SETTLE`), held below the line at which Convex warns of a transaction near its limits
   * for every record after the first ({@link Line}), and starts only while the transaction holds
   * that reserve and the most its run can spend before its handler's own reads (`Meter.record`,
   * from the fields it names), as a segment's read-ahead starts only while it holds a call's load
   * besides; otherwise, or once a record after the first crosses that bound within it, the call
   * answers the records it ran and the device sends the rest in the next, so a batch splits at a
   * record boundary and only a first record that alone needs more passes the line. The first record
   * of a call that cannot fit, or that crosses a limit, is refused `limitExceeded`, since no
   * fresher transaction would hold it. A record's run starts no nested call past what Convex reads
   * before the call's handler (`Meter.guard`), so every crossing is typed. The replica's pins go
   * last, under half of what the call has left, each answered taken or refused in order. A record
   * answered `reclaimed` or `acked` was pushed by a copy of its device's store (a store restored
   * from an older copy, {@link Reclaimed}): every record after it past the counter the replica is
   * settled through is answered `out-of-order`, writing nothing, so its device sends it again under
   * the fresh replica it takes, and every pin of the writer is released.
   */
  private async batch(ctx: Ctx, request: Batch): Promise<BatchAnswer> {
    const { component, manifest } = this.installation;
    if (
      ReplicaId.decode(request.replicaId) === undefined ||
      ReplicaId.decode(request.replicaRoot) === undefined
    )
      throw Push.#replicaIdRefused();
    const runtime = currentRuntime(request.runtime);
    const { deployment, replicaId, replicaRoot, acked, epoch } = request;
    const writer = Writer.replica(replicaId).bytes.slice().buffer;
    const records = request.records.map((pushed) => decodeRecord(new Uint8Array(pushed.record)));
    const envelopes = request.records.map((pushed, at) =>
      Envelopes.of(deployment, replicaId, runtime.contractId, pushed, records[at]?.counter ?? 0),
    );
    const meter = new Meter(ctx);
    const identity = await Identities.of(ctx);
    const key = identity ?? EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY;
    if (request.partition === undefined ? request.acked < 0 : request.partition !== key)
      return { answers: request.records.map(() => Push.#unbound()), pinned: [] };
    const caller = identity === undefined ? {} : { identity };
    let prepared: Prepared = { from: 0, answers: [], reads: [], pages: [], refused: [] };
    const lineages = new Lineages(ctx, this.installation);
    const hosting = (table: string, field: string, values: readonly Value[]) =>
      lineages.ids(table, field, values);
    let links = new Links(hosting);
    const answers: RecordAnswer[] = [];
    /** Whether the reads `prepare` read ahead hold: every record so far merged as authored. */
    let predicted = true;
    /** Whether every record of this call so far was admitted, so no admission is read ahead. */
    let admitted = true;
    /** Whether a record of this call queued a write, whose wake starts the sequencer after it. */
    let woken = false;
    /** The counter the replica is settled through, once a record of this call was reclaimed. */
    let reclaimed: number | undefined;
    /** The records the writer's fold cursors hold, from the call's first. */
    let folded = 0;
    /** Whether a record past `folded` names a field or queued a write, whose fold is handed on. */
    let owed = false;
    /** The records answered without running, from what the read-ahead read on the snapshot. */
    let unrun = 0;
    /**
     * The versions the settles of this call's records read in the transaction (`Tops.stood`): the
     * transaction's read of one already conflicts with the commit that deletes it, so no later
     * record of the call reads it again.
     */
    const settled = new Set<string>();
    /**
     * Answers a record `refuse` settled; one its replica's admission row does not admit is answered
     * as one that does not run, and the call reads the admission of its records after it ahead.
     */
    const answer = (at: number, { answer: answered, admitted: taken }: Settled): void => {
      answers.push(answered);
      if (taken) return;
      admitted = false;
      predicted = false;
      if (answered.outcome === "reclaimed" || answered.outcome === "acked")
        reclaimed = Math.max(reclaimed ?? answered.readyThrough, answered.readyThrough);
      prepared = { ...prepared, answers: prepared.answers.slice(0, at + 1 - prepared.from) };
    };
    for (const [at, pushed] of request.records.entries()) {
      const push = envelopes[at];
      if (push === undefined) break;
      const due =
        at >= prepared.from + prepared.answers.length ||
        (predicted && prepared.reads.length > 0 && at === prepared.from + prepared.reads.length);
      const fields = records[at]?.fields.length ?? 0;
      const reserve = at === 0 ? Meter.SETTLE : Push.#LATER;
      const need = Meter.plus(reserve, Meter.record(fields));
      if (due) {
        const short = await meter.shortfall(Meter.plus(need, Meter.plus(Meter.CALL, Meter.CALL)));
        if (short !== undefined) {
          if (at === 0)
            answer(
              at,
              await this.#refuse(ctx, request, writer, pushed, push, Push.#limited(short)),
            );
          break;
        }
        if (at > folded && owed) {
          folded = await this.#fold(ctx, request, writer, records, meter, folded, at);
          owed = folded < at;
        }
        const plain = this.#plain(request, records, at);
        owed ||= !plain;
        prepared = await this.#prepare(
          ctx,
          request,
          writer,
          envelopes,
          meter,
          caller,
          at,
          predicted,
          admitted && plain,
          reserve,
        );
        links = new Links(hosting);
      }
      if (prepared.crossed !== undefined) {
        if (at === 0) {
          const refusal = Push.#limited(prepared.crossed);
          answer(at, await this.#refuse(ctx, request, writer, pushed, push, refusal));
        }
        break;
      }
      if ("failed" in prepared) {
        predicted = false;
        const refusal = await Push.#refusal(ctx, prepared.failed, undefined);
        answer(at, await this.#refuse(ctx, request, writer, pushed, push, refusal));
        continue;
      }
      const answered = prepared.answers[at - prepared.from];
      if (answered !== null && answered !== undefined) {
        predicted = false;
        admitted = false;
        unrun += 1;
        answers.push({ ...answered, rows: [] });
        if (answered.outcome === "reclaimed" || answered.outcome === "acked")
          reclaimed = Math.max(reclaimed ?? answered.readyThrough, answered.readyThrough);
        continue;
      }
      if (reclaimed !== undefined) {
        unrun += 1;
        answers.push({ outcome: "out-of-order", seq: 0, readyThrough: reclaimed, rows: [] });
        continue;
      }
      const refused = prepared.refused.find((held) => held.at === at - prepared.from);
      if (refused !== undefined) {
        predicted = false;
        answer(at, await this.#refuse(ctx, request, writer, pushed, push, refused.error));
        continue;
      }
      const { args, ...rest } = pushed;
      lineages.clear();
      await lineages.find(args);
      const authored = await lineages.bind(recordOf(args) ?? {});
      const reads = predicted ? await links.whole(prepared.reads[at - prepared.from] ?? []) : [];
      const unsettled = (read: Read) => stood(read).filter((top) => !settled.has(Push.#top(top)));
      const run = (ahead: Read, named: readonly Named[]) => ({
        ...authored,
        [Transport.FIELD]: {
          replay: {
            deployment,
            replicaId,
            replicaRoot,
            contractId: runtime.contractId,
            epoch,
            acked,
            pushed: rest,
            pending: request.pending,
            wake: !woken,
            ahead,
            stood: unsettled(ahead),
            named,
          },
        },
      });
      /**
       * The read-ahead's rows travel in order while the run's arguments hold them ({@link Whole}):
       * the run reads the rest itself, a read a stored page, so it starts only while the call holds
       * those reads back too. A segment's first record was checked before its read-ahead.
       */
      const ahead: Read = [];
      const named = lineages.pairs(args);
      let used = DocumentSize.value([run(ahead, named)]);
      for (const row of reads) {
        used += DocumentSize.value([row, unsettled([row])]) - DocumentSize.value([[]]);
        if (used > LIMITS.functionArgumentBytes) break;
        ahead.push(row);
      }
      const argument = run(ahead, named);
      const standing = unsettled(ahead);
      const carried = new Set(ahead.flatMap(({ fields }) => fields.map(({ ref }) => ref)));
      const reserved = prepared.pages[at - prepared.from] ?? [];
      const pages = pushed.bases.reduce(
        (sum, { ref }, of) => (carried.has(ref) ? sum : sum + (reserved[of] ?? 0)),
        0,
      );
      const limits = await meter.within(
        pages > 0 ? Meter.plus(need, { databaseQueries: pages }) : due ? {} : need,
        reserve,
      );
      if (typeof limits === "string") {
        if (at === 0)
          answer(at, await this.#refuse(ctx, request, writer, pushed, push, Push.#limited(limits)));
        break;
      }
      if (pushed.oversize !== undefined) {
        predicted = false;
        const reason = Limit.arguments(PUSH, pushed.oversize);
        answer(at, await this.#refuse(ctx, request, writer, pushed, push, Push.#limited(reason)));
        continue;
      }
      if (pushed.failed !== undefined) {
        predicted = false;
        const refusal: Refused = {
          code: "EMBEDDED_REJECTED",
          reason: Push.#bounded(pushed.failed),
        };
        answer(at, await this.#refuse(ctx, request, writer, pushed, push, refusal));
        continue;
      }
      try {
        assertReplicated(manifest, pushed.functionName, "mutation");
        if (Object.hasOwn(authored, Transport.FIELD))
          throw hostedError(
            "EMBEDDED_INVALID_ARGUMENT",
            `Embedded mutation argument ${Transport.FIELD} is reserved.`,
          );
        const { queued, ...answer } = Push.#answer(
          await ctx.runMutation(Transport.reference<"mutation">(pushed.functionName), argument, {
            transactionLimits: limits,
          }),
        );
        for (const top of standing) settled.add(Push.#top(top));
        predicted &&= answer.outcome === "merge";
        woken ||= queued;
        owed ||= queued;
        answers.push(answer);
      } catch (error) {
        predicted = false;
        const limit = await Push.#limit(meter, error);
        if (limit !== undefined && at > 0) break;
        const refusal = await Push.#refusal(ctx, error, limit);
        const refused = await this.#refuse(ctx, request, writer, pushed, push, refusal, standing);
        answer(at, refused);
        for (const top of standing) settled.add(Push.#top(top));
        if (limit === undefined && refused.admitted)
          await this.#gone(
            ctx,
            pushed.bases.map(({ ref }) => ref),
            meter,
          );
      }
    }
    if (owed && answers.length < request.records.length && answers.length > folded)
      await this.#fold(ctx, request, writer, records, meter, folded, answers.length);
    // A record that ran read the replica's admission row in this transaction (`enqueue`,
    // `refuse`); when none did, `begin` reads it, which the answers read on the snapshot stand on.
    const guard = answers.length > 0 && answers.length === unrun;
    const pinned =
      request.pins.length > 0 || guard
        ? await this.#begin(ctx, writer, request, meter, caller)
        : [];
    if (pinned === undefined && guard) return { answers: [], pinned: [] };
    if (reclaimed !== undefined)
      await ctx.runMutation(component.sequencer.unpin, {
        replicaId,
        ...(await this.installation.search.handed()),
      });
    return { answers, pinned: pinned ?? [] };
  }

  /**
   * Hand the fold of the call's records `from..to` on to the writer's fold cursors
   * ({@link Cursor}), so the reads after them, in this call or the next, fold only the records
   * past them. Answers the records the cursors then hold: `to`, or `from` when the call has no room
   * for it.
   */
  async #fold(
    ctx: Ctx,
    request: Batch,
    writer: ArrayBuffer,
    records: readonly Authored[],
    meter: Meter,
    from: number,
    to: number,
  ): Promise<number> {
    const last = records[to - 1];
    if (last === undefined || !(await Push.#halves(meter, Push.#LATER))) return from;
    const handed = records.slice(from, to).map(({ counter, since }) => ({ counter, since }));
    try {
      await ctx.runMutation(
        this.installation.component.sequencer.fold,
        { writer, records: handed, epoch: request.epoch },
        { transactionLimits: Push.#half(await meter.residual(Push.#LATER)) },
      );
      return to;
    } catch (error) {
      if ((await Push.#limit(meter, error)) === undefined) throw error;
      return from;
    }
  }

  /**
   * Settle a record refused with `error`: rejected, its handler having thrown on the `B` it read
   * (`stood`), or `limitExceeded`. A call's first record past a limit is refused, since no
   * fresher call would hold it; a later one ends the call at its boundary and goes in the next.
   */
  async #refuse(
    ctx: Ctx,
    request: Batch,
    writer: ArrayBuffer,
    pushed: Batch["records"][number],
    push: ReturnType<typeof Envelopes.of>,
    error: Refused,
    stood: { field: string; needs: number }[] = [],
  ): Promise<Settled> {
    const identity = await Identities.of(ctx);
    const { admitted, ...refused } = await ctx.runMutation(
      this.installation.component.receipts.refuse,
      {
        writer,
        ...(identity === undefined ? {} : { identity }),
        record: pushed.record,
        root: request.replicaRoot,
        push,
        acked: request.acked,
        error,
        stood,
        epoch: request.epoch,
      },
    );
    return { answer: { ...refused, rows: [] }, admitted };
  }

  /** {@link Partitioned} */
  static #unbound(this: void): RecordAnswer {
    return { outcome: "unbound", seq: 0, readyThrough: -1, rows: [] };
  }

  /**
   * End the batch (`sequencer.begin`): its pins, as many as half of what the call has left holds,
   * and the replica's admission row, which the first read-ahead reads on the push's snapshot, read
   * in the push's transaction. Nothing when the call no longer holds the call's load, so its
   * device carries every pin again.
   */
  async #begin(
    ctx: Ctx,
    writer: ArrayBuffer,
    request: Batch,
    meter: Meter,
    caller: { identity?: string },
  ): Promise<PinAnswer[] | undefined> {
    if (!(await Push.#halves(meter, Meter.SETTLE))) return undefined;
    return await ctx.runMutation(
      this.installation.component.sequencer.begin,
      {
        writer,
        pins: request.pins,
        epoch: request.epoch,
        ...caller,
        ...(await this.installation.search.handed()),
      },
      { transactionLimits: Push.#half(await meter.residual(Meter.SETTLE)) },
    );
  }

  /** {@link Elsewhere} */
  async #gone(ctx: Ctx, refs: readonly string[], meter: Meter): Promise<void> {
    if (refs.length === 0) return;
    const load = Meter.plus(
      Push.#LATER,
      Meter.plus(Meter.plus(Meter.CALL, Meter.CALL), Meter.times(Meter.FIELD, refs.length)),
    );
    if ((await meter.shortfall(load)) !== undefined) return;
    try {
      await new Detach(ctx, this.installation).gone(
        refs,
        Push.#half(await meter.residual(Push.#LATER)),
      );
    } catch (error) {
      if ((await Push.#limit(meter, error)) === undefined) throw error;
    }
  }

  /** Whether half of what the call has left, less `reserve`, holds a call's load. */
  static async #halves(this: void, meter: Meter, reserve: Partial<Usage>): Promise<boolean> {
    const load = Meter.plus(reserve, Meter.plus(Meter.CALL, Meter.CALL));
    return (await meter.shortfall(load)) === undefined;
  }

  static #top(this: void, { field, needs }: { field: string; needs: number }): string {
    return `${needs}:${field}`;
  }

  /** Half of each limit `left` names. */
  static #half(this: void, left: Usage): { [limit: string]: number } {
    return Object.fromEntries(
      Object.entries(left).map(([limit, held]) => [limit, Math.floor(held / 2)]),
    );
  }

  /** Whether no record of the segment from `from` names a collaborative field ({@link Admitted}). */
  #plain(request: Batch, records: readonly Authored[], from: number): boolean {
    return request.records
      .slice(from, from + LIMITS.sequencerBatch)
      .every(
        ({ bases, reads }, at) =>
          records[from + at]?.fields.length === 0 &&
          bases.length === 0 &&
          reads.every(({ table }) => Heads.fields(this.installation, table).length === 0),
      );
  }

  /**
   * The admission and reads ahead of one sequencer batch of the call's records from `from`
   * (`LIMITS.sequencerBatch`, as many as the sequencer places of a field at once), as they stand
   * once the records before them merged, the reads held to half of what the call has left, so the
   * records keep the rest; past it, or once a record did not merge (`predicted` false), admission
   * alone, and each record reads its own. Each segment is one query, so none folds more records
   * than one batch, and the call reads ahead again as it reaches the end of the last. Admission
   * alone runs under what the call has left less a refusal's reserve, so a segment no transaction
   * holds is a typed limit, never an untyped failure of the whole call; admission that throws
   * otherwise is tried again for the segment's first record alone, which ends the segment there,
   * or, when that throws too, is that record's (`failed`), refused as its run's throw would be.
   * The first segment reads on the push's own snapshot (`useStaleSnapshot`, which convex-backend's
   * `clone_for_snapshot_query`
   * takes at the transaction's begin timestamp), outside its conflicts and its budget: before any
   * record runs the push has written nothing it reads, so it reads what the transaction would. What
   * a later commit could change under it the transaction reads again: the admission row its
   * answers stand on (`begin`), and the oldest version each record's `B` stands on, in the
   * record's settle (`stood`), once in the call. A later segment reads what the call's records
   * wrote, so it reads in the transaction. A `plain` segment reads nothing: each record runs, and
   * its settle reads its admission ({@link Admitted}).
   */
  async #prepare(
    ctx: Ctx,
    request: Batch,
    writer: ArrayBuffer,
    envelopes: ReturnType<typeof Envelopes.of>[],
    meter: Meter,
    caller: { identity?: string },
    from: number,
    predicted: boolean,
    plain: boolean,
    reserve: Partial<Usage>,
  ): Promise<Prepared> {
    const { component } = this.installation;
    const segment = request.records.slice(from, from + LIMITS.sequencerBatch);
    if (plain)
      return {
        from,
        answers: segment.map(() => null),
        reads: [],
        pages: segment.map(() => []),
        refused: [],
      };
    const records = segment.flatMap((pushed, at) => {
      const push = envelopes[from + at];
      if (push === undefined) return [];
      const rows = predicted
        ? [
            ...new Map(pushed.reads.map((row) => [`${row.table}\u0000${row.rowId}`, row])).values(),
          ].flatMap(({ table, rowId }) => Heads.rows(this.installation, table, [rowId]))
        : [];
      return [{ record: pushed.record, push, rows, bases: pushed.bases }];
    });
    const half = Push.#half(await meter.residual(reserve));
    const snapshot = from === 0 ? { useStaleSnapshot: true } : {};
    try {
      return {
        from,
        ...(await ctx.runQuery(
          component.sequencer.prepare,
          { writer, root: request.replicaRoot, records, ...caller },
          { transactionLimits: half, ...snapshot },
        )),
      };
    } catch {
      // Admission alone, of the segment and then of its first record: a record whose admission
      // throws is refused, and the records beside it go on, as a record whose run throws is.
      const alone = records.map((record) => ({ ...record, rows: [] }));
      let failed: unknown;
      for (const admitted of alone.length > 1 ? [alone, alone.slice(0, 1)] : [alone]) {
        try {
          return {
            from,
            ...(await ctx.runQuery(
              component.sequencer.prepare,
              { writer, root: request.replicaRoot, ...caller, records: admitted },
              { transactionLimits: await meter.residual(reserve), ...snapshot },
            )),
          };
        } catch (error) {
          const crossed = await meter.refuse(error);
          if (crossed !== undefined)
            return {
              from,
              answers: [],
              reads: [],
              pages: [],
              refused: [],
              crossed: crossed.data.message,
            };
          failed = error;
        }
      }
      return { from, answers: [], reads: [], pages: [], refused: [], failed };
    }
  }

  /** The Convex limit a record's run crossed, by Convex's text or the component's compile. */
  static async #limit(meter: Meter, error: unknown): Promise<string | undefined> {
    const crossed = (await meter.refuse(error))?.data.message;
    if (crossed !== undefined) return crossed;
    const data = error instanceof ConvexError ? recordOf(error.data) : undefined;
    return data?.code === "EMBEDDED_INADMISSIBLE" && data.refusal === "limitExceeded"
      ? typeof data.message === "string"
        ? data.message
        : "limitExceeded"
      : undefined;
  }

  /** A refusal `limitExceeded` for `reason`. */
  static #limited(this: void, reason: string): Refused {
    return {
      code: "EMBEDDED_INADMISSIBLE",
      refusal: "limitExceeded",
      reason: Push.#bounded(reason),
    };
  }

  /** Why a refused record wrote nothing, as its device and a resend read it. */
  static async #refusal(ctx: Ctx, error: unknown, limit: string | undefined): Promise<Refused> {
    if (limit !== undefined) return Push.#limited(limit);
    const { requestId } = await ctx.meta.getRequestMetadata();
    const disclosed = redacted(error, requestId);
    return {
      code: "EMBEDDED_REJECTED",
      reason: Push.#bounded(disclosed.message),
      ...("data" in disclosed ? { data: disclosed.data } : {}),
    };
  }

  static #bounded(this: void, reason: string): string {
    return Array.from(reason).slice(0, WIRE_REASON_CHARS).join("");
  }

  /** {@link Forward} */
  private async forward(
    ctx: Ctx,
    request: Extract<Request, { kind: "forward" }>,
  ): Promise<Forwarded> {
    if (
      ReplicaId.decode(request.replicaId) === undefined ||
      ReplicaId.decode(request.replicaRoot) === undefined
    )
      throw Push.#replicaIdRefused();
    currentRuntime(request.runtime);
    const { functionName, replicaId, replicaRoot, shown } = request;
    assertReplicated(this.installation.manifest, functionName, "mutation");
    const authored = recordOf(request.args) ?? {};
    if (Object.hasOwn(authored, Transport.FIELD))
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `Embedded mutation argument ${Transport.FIELD} is reserved.`,
      );
    return await ctx.runMutation(Transport.reference<"mutation">(functionName), {
      ...authored,
      [Transport.FIELD]: { forward: { replicaId, replicaRoot, shown } },
    });
  }

  /** A record's answer as its replicated mutation returned it. */
  static #answer(this: void, value: unknown): Replayed {
    const answered = recordOf(value);
    if (
      typeof answered?.outcome !== "string" ||
      !Array.isArray(answered.rows) ||
      typeof answered.queued !== "boolean"
    )
      throw hostedError(
        "EMBEDDED_INVARIANT",
        "An Embedded mutation transport answered a replay with no record answer.",
      );
    // The transport's own return, which its validator checked.
    return answered as Replayed;
  }

  /**
   * A replica's upload of a file it stored. `upload` reserves it under the caller's identity and
   * replica by its local id, digest and size, and answers an upload URL, or the file an earlier
   * attempt bound. `uploaded` binds the file that URL stored once the digest and size Convex
   * recorded for it are the ones reserved. Every file the deployment admits through this endpoint
   * is bound to the replica that reserved it, so it is the deployment's copy of that device's
   * file, and the replay of the device's own delete removes it.
   */
  private async upload(
    ctx: Ctx,
    request: Extract<Request, { kind: "upload" | "uploaded" }>,
  ): Promise<UploadAnswer> {
    const { component } = this.installation;
    if (ReplicaId.decode(request.replicaId) === undefined) throw Push.#replicaIdRefused();
    currentRuntime(request.runtime);
    if (request.localStorageId.length === 0) {
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "An upload's localStorageId is empty.");
    }
    const identity = await Identities.of(ctx);
    const key = {
      ...(identity === undefined ? {} : { identity }),
      replicaId: request.replicaId,
      localStorageId: request.localStorageId,
    };
    if (request.kind === "upload") {
      if (!/^[0-9a-f]{64}$/.test(request.sha256)) {
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          "An upload's sha256 must be a lowercase 64-character hex digest.",
        );
      }
      if (!Number.isSafeInteger(request.size) || request.size < 0) {
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          "An upload's size must be a nonnegative safe integer.",
        );
      }
      const bound = await ctx.runMutation(component.protocol.reserve, {
        request: { ...key, sha256: request.sha256, size: request.size },
        epoch: request.epoch,
      });
      return bound === null
        ? { uploadUrl: await ctx.storage.generateUploadUrl() }
        : { storageId: bound };
    }
    const storageId = ctx.db.system.normalizeId("_storage", request.storageId);
    const stored = storageId === null ? null : await ctx.db.system.get("_storage", storageId);
    if (stored === null) {
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", `File ${request.storageId} not found.`);
    }
    return {
      storageId: await ctx.runMutation(component.protocol.bind, {
        request: {
          ...key,
          storageId: stored._id,
          // A `_storage` document carries its digest base64; a reservation keeps it hex.
          sha256: Hex.encode(unbase64(stored.sha256)),
          size: stored.size,
          creationTime: stored._creationTime,
        },
        epoch: request.epoch,
      }),
    };
  }

  /**
   * Open a snapshot of a field the caller's page disclosed, under its capability, taking its first
   * pin where `pin` asks ({@link Opened}).
   */
  private async open(
    ctx: Ctx,
    request: Extract<Request, { kind: "open" }>,
  ): Promise<Infer<typeof openedAnswerValidator>> {
    if (ReplicaId.decode(request.replicaId) === undefined) throw Push.#replicaIdRefused();
    currentRuntime(request.runtime);
    const identity = await Identities.of(ctx);
    const opened = await ctx.runMutation(this.installation.component.sequencer.open, {
      writer: Writer.replica(request.replicaId).bytes.slice().buffer,
      epoch: request.epoch,
      fields: request.fields,
      ids: this.installation.idFields,
      ...(identity === undefined ? {} : { identity }),
      ...(await this.installation.search.handed()),
    });
    return { opened };
  }

  /** Closes each snapshot once its device installed it. */
  private async close(
    ctx: Ctx,
    request: Extract<Request, { kind: "close" }>,
  ): Promise<Infer<typeof closedAnswerValidator>> {
    currentRuntime(request.runtime);
    const identity = await Identities.of(ctx);
    const closed = await ctx.runMutation(this.installation.component.sequencer.close, {
      holds: request.holds,
      epoch: request.epoch,
      ...(identity === undefined ? {} : { identity }),
      ...(await this.installation.search.handed()),
    });
    return { closed };
  }

  static #replicaIdRefused(this: void) {
    return hostedError(
      "EMBEDDED_INVALID_ARGUMENT",
      "Replica ID must be a nonzero lowercase 32-hex value.",
    );
  }
}
