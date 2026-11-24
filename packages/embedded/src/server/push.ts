import { ConvexError, v, type Infer, type Value } from "convex/values";
import {
  mutationGeneric,
  type GenericDataModel,
  type GenericDocument,
  type GenericMutationCtx,
  type RegisteredMutation,
} from "convex/server";

import { ReplicaId } from "../component/replicaid";
import { Meter, type Opened } from "../component/meter";
import type { Dropped } from "../component/sequenced/collect";
import { Lineage } from "../component/sequenced/lineage";
import { Handed } from "../component/sequenced/handed";
import type { Tailed } from "../component/sequenced/tail";
import { epochValidator, type Refused } from "../component/sequenced/answers";
import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY, currentRuntime } from "../contract/wire";
import { unbase64 } from "../lib/base64";
import { Hasher, Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import { hashValue } from "../lib/hash";
import { hostedError, peerRefused } from "../lib/error";
import { Limit, type Usage } from "../lib/limit";
import { LIMITS } from "../lib/limits";
import { record as recordOf } from "../lib/record";
import { DocumentSize } from "../lib/size";
import { Writer } from "../sequence/id";
import { Schema } from "../sequence/schema";
import { fieldValue } from "../schema/field";
import {
  type Batch,
  type BatchAnswer,
  batchAnswerValidator,
  type Forwarded,
  type HeldAnswer,
  forwardedValidator,
  batchValidator,
  Envelopes,
  type Ran,
  type RecordAnswer,
  type Replayed,
  type RunRequest,
  runtimeRequestValidator,
} from "./batch";
import { Bases, type Prepared, type RecordField, type Seen } from "./bases";
import { Chain } from "./chain";
import { Heads, type Preparing } from "./heads";
import type { Place } from "./folds";
import { Lineages } from "./lineage";
import type { Installation } from "./installation";
import { assertReplicated, type Placements, unplaced } from "./query";
import { Marks } from "./marks";
import { Principal } from "./principal";
import { Runs } from "./runs";
import { Settle } from "./settle";
import { Transport } from "./transport";
import type { Born, Collected, Delta, Snapshot, Tail } from "../../../../docs/spec/fields/log.yaml";
import type { Seeded } from "../../../../docs/spec/fields/log.yaml";
import type { Verdicts } from "../../../../docs/spec/fields/merge.yaml";
import type { Refused as Reclaimed } from "../../../../docs/spec/sync/reclaim.yaml";
import type { Begin, Pushed } from "../../../../docs/spec/sync/reset.md";
import type { Admitted, Run, Runs as RunsLaw } from "../../../../docs/spec/mutations/replay.yaml";
import { Scan, type Step } from "./scan";
import type { Carried, Forward } from "../../../../docs/spec/sync/push.yaml";
import type {
  Carried as CarriedLaw,
  Partitioned,
} from "../../../../docs/spec/mutations/admission.yaml";
import type { Members } from "../../../../docs/spec/sync/peers.yaml";
import type {
  Line,
  Room,
  Started,
  System,
} from "../../../../docs/spec/runtime/limits/transactions.yaml";

/** {@link Seeded}, {@link Begin}, {@link Forward} */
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
  /** {@link Seeded} */
  v.object({
    kind: v.literal("open"),
    runtime: runtimeRequestValidator,
    epoch: epochValidator,
    fields: v.array(
      v.object({
        table: v.string(),
        rowId: v.string(),
        field: v.string(),
        digest: v.string(),
        cap: v.optional(v.string()),
        upTo: v.optional(v.int64()),
      }),
    ),
  }),
  v.object({ kind: v.literal("reset"), runtime: runtimeRequestValidator }),
  /** {@link Members}: `proof` is `key`'s signature of its principal and itself. */
  v.object({
    kind: v.literal("directory"),
    runtime: runtimeRequestValidator,
    replicaId: v.string(),
    key: v.bytes(),
    relay: v.optional(v.string()),
    proof: v.bytes(),
  }),
  v.object({
    kind: v.literal("forward"),
    replicaId: v.string(),
    replicaRoot: v.string(),
    runtime: runtimeRequestValidator,
    functionName: v.string(),
    args: v.any(),
  }),
);

/** {@link Seeded} */
const openAnswerValidator = v.object({
  fields: v.array(v.object({ field: v.string(), cap: v.string(), upTo: v.int64() })),
});
type OpenAnswer = Infer<typeof openAnswerValidator>;

const uploadAnswerValidator = v.union(
  v.object({ uploadUrl: v.string() }),
  v.object({ storageId: v.string() }),
);
type UploadAnswer = Infer<typeof uploadAnswerValidator>;

type Request = Infer<typeof pushRequestValidator>;

/** The endpoint as Convex names it in a refusal of its arguments. */
const PUSH = "embedded:push";
type Ctx = GenericMutationCtx<GenericDataModel>;

export class Push {
  /**
   * What a call holds back once its first record ran: a refusal's reserve below the line at which
   * Convex warns of a transaction near its limits ({@link Meter.LINE}).
   */
  static readonly #LATER: Partial<Usage> = Meter.plus(Meter.SETTLE, Meter.LINE);
  /** {@link RunsLaw} */
  static readonly #RUN = 3;
  readonly mutation: RegisteredMutation<
    "public",
    { request: Request },
    Promise<BatchAnswer | UploadAnswer | Forwarded | OpenAnswer | null>
  >;

  constructor(private readonly installation: Installation) {
    this.mutation = mutationGeneric({
      args: { request: pushRequestValidator },
      returns: v.union(
        batchAnswerValidator,
        uploadAnswerValidator,
        forwardedValidator,
        openAnswerValidator,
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
          case "forward":
            return await this.forward(ctx, request);
          case "directory":
            return await this.list(ctx, request);
          case "reset":
            currentRuntime(request.runtime);
            await ctx.runMutation(this.installation.component.contracts.reset, {});
            return null;
        }
      },
    });
  }

  /**
   * {@link Run}, {@link Pushed}, {@link Admitted}, {@link Line}, {@link Reclaimed}, {@link Delta},
   * {@link Born}, {@link Started}, {@link System}, {@link Room}
   */
  private async batch(ctx: Ctx, request: Batch): Promise<BatchAnswer> {
    const { manifest } = this.installation;
    if (
      ReplicaId.decode(request.replicaId) === undefined ||
      ReplicaId.decode(request.replicaRoot) === undefined
    )
      throw Push.#replicaIdRefused();
    const runtime = currentRuntime(request.runtime);
    if (request.carried === true) Push.#carried(request);
    const { deployment, replicaId, replicaRoot, acked, epoch } = request;
    const marked = request.carried === true ? { carried: true as const } : {};
    const writer = Writer.replica(replicaId).bytes.slice().buffer;
    const meter = new Meter(ctx);
    const marks = new Marks();
    const calling = marks.now();
    const opened: Opened = { count: 0 };
    const guarded = Meter.guard(ctx, opened);
    const identity = (await Principal.open(guarded))?.key;
    const key = identity ?? EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY;
    if (request.partition === undefined ? request.acked < 0 : request.partition !== key)
      return {
        answers: request.records.map(() => Push.#unbound()),
        room: await Push.#room(meter, {}, undefined, {}, 0, { bytes: 0, largest: 0 }),
      };
    const lineages = new Lineages(guarded, this.installation);
    const answers: RecordAnswer[] = [];
    /** The counter the replica is settled through, once a record of this call was reclaimed. */
    let reclaimed: number | undefined;
    /** {@link Admitted} */
    let through = -1;
    const written = new Map<string, { table: string; rowId: string }>();
    const missing = new Set<string>();
    const scan = new Scan();
    const tails = new Map<string, Handed>();
    const woken = new Map<string, string>();
    const born = new Map<string, unknown>();
    let folds: Partial<Usage> = {};
    let hold: Partial<Usage> = {};
    const result = { bytes: DocumentSize.value({ answers: [], room: 0 }), largest: 0 };
    const answer = (held: RecordAnswer): void => {
      const bytes = DocumentSize.value(held);
      result.bytes += bytes;
      result.largest = Math.max(result.largest, bytes);
      answers.push(held);
    };
    let costliest = 0;
    const refuse = async (
      pushed: Batch["records"][number],
      error: Refused,
      gone: Dropped[] = [],
      lookup = true,
      held?: readonly HeldAnswer[],
    ): Promise<void> => {
      const raw = recordOf(pushed.args) ?? {};
      const args = lookup ? await lineages.bind(raw) : raw;
      const { admitted, ...refused } = await guarded.runMutation(
        this.installation.component.receipts.refuse,
        {
          writer,
          ...(identity === undefined ? {} : { identity }),
          root: replicaRoot,
          envelope: Envelopes.of(deployment, replicaId, runtime.contractId, { ...pushed, args }),
          clock: pushed.clock,
          minted: pushed.minted,
          ...(pushed.chain === undefined ? {} : { chain: pushed.chain }),
          rows: pushed.fields.map(({ row }) => row),
          acked,
          error,
          epoch,
          gone,
          ...(held === undefined ? {} : { held: [...held] }),
        },
      );
      answer({ ...refused, rows: [] });
      if (admitted) return;
      through = Math.max(through, refused.readyThrough);
      if (refused.outcome === "reclaimed" || refused.outcome === "acked")
        reclaimed = Math.max(reclaimed ?? refused.readyThrough, refused.readyThrough);
    };
    const { component, kinds } = this.installation;
    let cut = false;
    if (request.asked !== undefined && request.asked.length > 0)
      for (const told of await guarded.runMutation(component.receipts.asked, {
        replicaId,
        ...(identity === undefined ? {} : { identity }),
        root: replicaRoot,
        epoch,
        records: request.asked,
      })) {
        if (answers.length > 0 && result.bytes + result.largest > LIMITS.functionResultBytes) {
          cut = true;
          break;
        }
        answer({ ...told, rows: [] });
        if (told.handle === undefined)
          reclaimed = Math.max(reclaimed ?? told.readyThrough, told.readyThrough);
        else through = Math.max(through, told.readyThrough);
      }
    if (request.held !== undefined && request.held.writer !== Hex.encode(new Uint8Array(writer)))
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "a push's held writer is not its replica's");
    if (request.held !== undefined) Push.#members(request.held.members);
    const heads =
      request.held === undefined
        ? undefined
        : new Heads(
            ctx,
            this.installation,
            request.held,
            [
              ...new Map(
                (await lineages.bindFields(request.records.flatMap(({ held }) => held ?? []))).map(
                  ({ field, table, rowId, name }) =>
                    [field, { field, table, rowId, name }] as const,
                ),
              ).values(),
            ],
            request.records.map(({ held }) => held ?? []),
          );
    const before = async ({ table, rowId, name }: Place): Promise<Value | undefined> => {
      if (!written.has(`${table}\u0000${rowId}`)) return undefined;
      const id = ctx.db.normalizeId(table, rowId);
      const value: Value | undefined = (id === null ? null : await ctx.db.get(table, id))?.[name];
      return value;
    };
    const holding = async (
      pushed: Batch["records"][number],
    ): Promise<{ record: Batch["records"][number]; preparing?: Preparing }> => {
      if (heads === undefined || pushed.held === undefined) return { record: pushed };
      const record = { ...pushed, held: await lineages.bindFields(pushed.held) };
      return { record, preparing: await heads.prepare(record, before) };
    };
    const judged = async (
      record: Batch["records"][number],
      replayed: Replayed,
    ): Promise<HeldAnswer[] | undefined> =>
      heads === undefined || record.held === undefined
        ? undefined
        : await heads.judge(
            record,
            ({ table, rowId, name }) =>
              replayed.heads?.find(
                (entry) => entry.table === table && entry.rowId === rowId && entry.name === name,
              )?.written,
          );
    const prepared = new Map<
      number,
      {
        seen: Prepared["seen"];
        names: readonly string[];
        prior: ReadonlyMap<string, number>;
        fields: RecordField[];
        inserting: string[];
        head: boolean;
      }
    >();
    const gathered = new Map<string, RunRequest["rows"][number]>();
    const leaves = new Map<string, { value: Value | undefined; at: number }>();
    const chained = (index: number): string[] =>
      (prepared.get(index)?.seen ?? []).flatMap(({ field, view }) => {
        const seen: Seen = view;
        return seen.chained === true ? [field] : [];
      });
    const stale = (index: number, from: number): boolean => {
      const entry = prepared.get(index);
      if (entry === undefined) return false;
      if (entry.names.some((name) => written.has(name))) return true;
      return chained(index).some((field) => {
        const prior = entry.prior.get(field);
        return prior !== undefined && prior < from && leaves.get(field)?.at !== prior;
      });
    };
    const carried = new Map<number, NonNullable<Ran["refused"]>>();
    let bound = Number.POSITIVE_INFINITY;
    let formed = 0;
    const settled = async (
      pushed: Batch["records"][number],
      rows: Partial<Usage>,
      replayed: Replayed,
      held?: readonly HeldAnswer[],
    ): Promise<void> => {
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
        ...replied
      } = replayed;
      const named = Push.#refs(await lineages.bindFields(pushed.fields));
      for (const row of wrote) written.set(`${row.table}\u0000${row.rowId}`, row);
      for (const { field, tail } of read) {
        tails.set(field, (tails.get(field) ?? new Handed()).merge(tail));
        if (!named.has(field)) unnamed.add(field);
      }
      for (const { field, job } of moved) woken.set(field, job);
      for (const { field, kind } of started) born.set(field, kind);
      if ([...named, ...started.map(({ field }) => field)].some((field) => born.has(field)))
        folds = Meter.plus(folds, rows);
      const verdicts = Push.#verdicts(held ?? []);
      answer(verdicts.length === 0 ? replied : { ...replied, held: verdicts });
    };
    const learned = ({ unmetered: snapshot, named: known, numbers }: Replayed): void => {
      unmetered = Meter.more(unmetered, snapshot);
      lineages.hand(known, numbers);
    };
    const counted = (began: number, replayed: Replayed): void => {
      opened.count += replayed.contexts;
      costliest = Math.max(costliest, opened.count - began);
      learned(replayed);
    };
    const viewed = async (
      walked: readonly { at: number; fields: RecordField[]; inserting: string[] }[],
      stored: (row: { table: string; rowId: string }) => GenericDocument | null,
    ): Promise<{ views: { at: number; seen: Prepared["seen"] }[]; ended?: string }> => {
      const slots = new Map<string, number>();
      const asked: { field: string; kind: unknown; digest: string; tail?: Tailed }[] = [];
      for (const entry of walked)
        for (const { table, rowId, field, ref } of entry.fields) {
          if (slots.has(ref)) continue;
          slots.set(ref, asked.length);
          const tail = tails.get(ref)?.wire;
          const value = fieldValue(stored({ table, rowId }) ?? {}, field);
          asked.push({
            field: ref,
            kind: kinds.get(table)?.get(field),
            digest: hashValue(Domain.PLAIN, value ?? null),
            ...(tail === undefined ? {} : { tail }),
          });
        }
      const walking = marks.now();
      const walk = await guarded.runQuery(
        component.fields.walk,
        {
          writer,
          at: ctx.meta.getSnapshotTs(),
          inserting: walked.flatMap(({ inserting }) => inserting),
          fields: asked,
          records: walked.map(({ at, fields }) => {
            const pushed = request.records[at];
            return {
              counter: pushed?.counter ?? 0,
              clock: pushed?.clock ?? 0,
              minted: pushed?.minted ?? 0,
              seq: at + 1,
              rows: fields.map(({ ref, row }) => ({
                field: slots.get(ref) ?? 0,
                row: row ?? new ArrayBuffer(0),
              })),
            };
          }),
        },
        { useStaleSnapshot: true },
      );
      marks.add("walk", walking);
      const views: { at: number; seen: Prepared["seen"] }[] = [];
      for (const [k, cuts] of walk.records.entries()) {
        const entry = walked[k];
        if (entry === undefined) break;
        views.push({
          at: entry.at,
          seen: entry.fields.map(({ ref }, j) => {
            const cut = cuts[j];
            return {
              field: ref,
              view: {
                tail: cut?.tail ?? new Handed().wire,
                started: true,
                cuts: cut?.step ?? [],
                through: cut?.own ?? [],
                ...(cut?.chained === true ? { chained: true } : {}),
                ...(cut?.rendered === undefined ? {} : { rendered: cut.rendered }),
                full: false,
                unstated: false,
                lagged: false,
                below: false,
                ...(cut?.named === undefined ? {} : { named: cut.named }),
                ...(k === 0 && j === 0 ? { read: walk.read } : {}),
              },
            };
          }),
        });
      }
      return { views, ...(walk.ended === undefined ? {} : { ended: walk.ended }) };
    };
    /** {@link Walk}: a kept view's record that begins a run is walked again alone, for the
     * render and the tail only a walk's first record is answered. */
    const headed = async (at: number, room: number): Promise<void> => {
      const entry = prepared.get(at);
      if (entry === undefined || entry.head || room - Push.#RUN < 2) return;
      const { views, ended } = await viewed(
        [{ at, fields: entry.fields, inserting: entry.inserting }],
        (row) => gathered.get(`${row.table}\u0000${row.rowId}`)?.row ?? null,
      );
      const view = views[0];
      Transport.why("prepare", at, 1, "headed", views.length, ended ?? "end");
      if (view === undefined) prepared.delete(at);
      else prepared.set(at, { ...entry, seen: view.seen, prior: new Map(), head: true });
    };
    const prepare = async (from: number, room: number): Promise<void> => {
      const module = Transport.module(request.records[from]?.functionName ?? "");
      const key = ({ table, rowId }: { table: string; rowId: string }): string =>
        `${table}\u0000${rowId}`;
      const inserted = new Set<string>();
      const scanned = await scan.take(
        from,
        request.records.length,
        async (at): Promise<Step<{ at: number; fields: RecordField[]; inserting: string[] }>> => {
          if (room - Push.#RUN < 2) return { stop: "room" };
          const pushed = request.records[at];
          if (pushed === undefined) return { stop: "none" };
          const unrun =
            Transport.module(pushed.functionName) !== module
              ? "module"
              : Push.#unrun(pushed, through, lineages, manifest);
          if (unrun !== undefined) return { stop: unrun };
          const rows = [...pushed.fields, ...(pushed.held ?? [])].map(({ rowId }) => rowId);
          if (lineages.names([pushed.args, rows], inserted)) return { stop: "inserted" };
          const bindings = await lineages.bindFields(pushed.fields);
          let fields: RecordField[];
          try {
            fields = Bases.named(bindings);
          } catch (error) {
            if (error instanceof ConvexError) return { stop: "forged" };
            throw error;
          }
          if (fields.some((row) => written.has(key(row)))) return { stop: "written" };
          if (fields.some((row) => missing.has(key(row)))) return { stop: "missing" };
          const inserting = pushed.inserts.flatMap(({ localId }) =>
            localId === undefined ? [] : [localId],
          );
          for (const id of inserting) inserted.add(id);
          return { entry: { at, fields, inserting } };
        },
      );
      const { stop } = scanned;
      let run = scanned.run;
      if (run.length < 2) {
        scan.barren(from + run.length);
        Transport.why("prepare", from, run.length, "short", stop);
        return;
      }
      const named = [
        ...new Map(
          run.flatMap(({ at, fields }) =>
            [...fields, ...(request.records[at]?.held ?? [])].map(
              ({ table, rowId }) => [key({ table, rowId }), { table, rowId }] as const,
            ),
          ),
        ).values(),
      ];
      const { rows: read, at: snapshot } = await guarded.runQuery(
        Settle.ROWS,
        { rows: named.map(({ table, rowId }) => ({ table, id: rowId })) },
        { useStaleSnapshot: true },
      );
      if (snapshot !== ctx.meta.getSnapshotTs()) {
        scan.barren(from + run.length);
        Transport.why("prepare", from, run.length, "snapshot");
        return;
      }
      const rows = new Map(named.map((row, at) => [key(row), read[at] ?? null]));
      for (const [held, row] of rows) if (row === null) missing.add(held);
      const absent = run.findIndex((entry) => entry.fields.some((row) => missing.has(key(row))));
      if (absent !== -1) run = run.slice(0, absent);
      if (run.length < 2) {
        scan.barren(from + run.length + 1);
        Transport.why("prepare", from, run.length, "null");
        return;
      }
      const walked: typeof run = [];
      for (const entry of run) {
        if (entry.fields.some(({ row }) => row === undefined)) break;
        walked.push(entry);
      }
      if (walked.length < 2) {
        scan.barren(from + run.length);
        Transport.why("prepare", from, run.length, "unwritten");
        return;
      }
      const { views, ended } = await viewed(walked, (row) => rows.get(key(row)) ?? null);
      Transport.why("prepare", from, run.length, "viewed", views.length, ended ?? stop);
      if (views.length < 2) {
        scan.barren(from + views.length + 1);
        return;
      }
      prepared.clear();
      const last = new Map<string, number>();
      for (const [k, { at, fields }] of walked.slice(0, views.length).entries()) {
        for (const { table, rowId } of [...fields, ...(request.records[at]?.held ?? [])])
          gathered.set(key({ table, rowId }), {
            table,
            rowId,
            row: rows.get(key({ table, rowId })) ?? null,
          });
        const prior = new Map<string, number>();
        for (const { ref } of fields) {
          const before = last.get(ref);
          if (before !== undefined) prior.set(ref, before);
          last.set(ref, at);
        }
        prepared.set(at, {
          seen: views[k]?.seen ?? [],
          names: fields.map(key),
          prior,
          fields,
          inserting: walked[k]?.inserting ?? [],
          head: k === 0,
        });
      }
    };
    let most: Partial<Usage> = {};
    let ran: Usage | undefined;
    let lookedMost = 0;
    let unmetered = Meter.UNREAD;
    const unnamed = new Set<string>();
    for (let at = 0; !cut && at < request.records.length; at += 1) {
      const pushed = request.records[at];
      if (pushed === undefined) break;
      const used = Meter.usage(await meter.metrics());
      if (ran !== undefined) most = Meter.most(most, ran, used);
      ran = used;
      if (reclaimed !== undefined) {
        answer({ outcome: "out-of-order", readyThrough: reclaimed, rows: [] });
        continue;
      }
      const began = opened.count;
      const births = Math.ceil((born.size + pushed.fields.length) / LIMITS.arrayItems);
      const room = LIMITS.pushContexts - opened.count - LIMITS.settleContexts - births;
      if (at > 0 && (result.bytes + result.largest > LIMITS.functionResultBytes || room < 1)) {
        cut = true;
        break;
      }
      if (pushed.counter <= through) {
        await refuse(pushed, Runs.limited("a record its replica already answered"));
        continue;
      }
      const rows = this.#rows(pushed);
      hold = Meter.max(hold, rows);
      const reserve = Meter.plus(Meter.plus(at === 0 ? Meter.SETTLE : Push.#LATER, folds), rows);
      const { args, ...rest } = pushed;
      lineages.clear();
      const ids = [args, pushed.fields.map(({ rowId }) => rowId)];
      const inserting = pushed.inserts.flatMap(({ localId }) =>
        localId === undefined ? [] : [localId],
      );
      const looked = lineages.asked(ids, inserting);
      lookedMost = Math.max(lookedMost, looked);
      const need = Meter.plus(reserve, Meter.record(looked));
      const short = Meter.short(await meter.metrics(), need);
      if (short !== undefined) {
        // The lookup a bound claim needs is the cost the record is short of, so it claims raw.
        if (at === 0) await refuse(pushed, Runs.limited(short), [], false);
        cut = true;
        break;
      }
      if (pushed.oversize !== undefined) {
        await refuse(pushed, Runs.limited(Limit.arguments(PUSH, pushed.oversize)));
        continue;
      }
      if (pushed.failed !== undefined) {
        await refuse(pushed, { code: "EMBEDDED_REJECTED", reason: Runs.bounded(pushed.failed) });
        continue;
      }
      const stray = lineages.stray(pushed.fields);
      if (stray !== undefined) {
        await refuse(pushed, {
          code: "EMBEDDED_REJECTED",
          reason: Runs.bounded(`Embedded field row ${stray} is not an id of its replicated table.`),
        });
        continue;
      }
      await lineages.find(ids, inserting);
      const authored = await lineages.bind(recordOf(args) ?? {});
      const fields = await lineages.bindFields(pushed.fields);
      const limits = await meter.residual(reserve);
      const refs = new Set([...Push.#refs(fields), ...unnamed]);
      const failed = carried.get(at);
      let shared = false;
      try {
        assertReplicated(manifest, pushed.functionName, "mutation");
        if (Object.hasOwn(authored, Transport.FIELD))
          throw hostedError(
            "EMBEDDED_INVALID_ARGUMENT",
            `Embedded mutation argument ${Transport.FIELD} is reserved.`,
          );
        if (failed !== undefined) throw new ConvexError({ [Transport.RUN]: failed });
        shared = true;
        if (stale(at, at)) prepared.delete(at);
        if (!prepared.has(at)) await prepare(at, room);
        else if (prepared.has(at + 1) && at + 1 < bound && !stale(at + 1, at))
          await headed(at, room);
        if (prepared.has(at) && prepared.has(at + 1) && at + 1 < bound) {
          const records: RunRequest["records"] = [];
          const held: {
            pushed: Batch["records"][number];
            rows: Partial<Usage>;
            record: Batch["records"][number];
            refs: ReadonlySet<string>;
            names: ReadonlySet<string>;
            bytes: number;
          }[] = [];
          const shown = new Set<string>();
          let unheld: Extract<Preparing, { kind: "refused" }> | undefined;
          for (let next = at; next < bound; next += 1) {
            const record = request.records[next];
            const seen = prepared.get(next)?.seen;
            if (record === undefined || seen === undefined || (next > at && stale(next, at))) break;
            const { record: holdingRecord, preparing } = await holding(record);
            if (preparing?.kind === "refused") {
              if (next === at) unheld = preparing;
              break;
            }
            const { args: given, ...other } = record;
            const bound_ = next === at ? fields : await lineages.bindFields(record.fields);
            const used_ = next === at ? rows : this.#rows(record);
            const heads = preparing?.held.map(({ read, ...head }) => {
              const field = `${head.table}\u0000${head.rowId}\u0000${head.name}`;
              if (shown.has(field)) return head;
              shown.add(field);
              return { ...head, read };
            });
            const entry: RunRequest["records"][number] = {
              functionName: record.functionName,
              args: next === at ? authored : await lineages.bind(recordOf(given) ?? {}),
              seq: next + 1,
              pushed: { ...other, fields: bound_ },
              need: Meter.plus(Meter.plus(Meter.plus(Push.#LATER, folds), used_), Meter.record(0)),
              rows: used_,
              seen: [...seen],
              ...(heads === undefined ? {} : { heads }),
            };
            records.push(entry);
            const refs = Push.#refs(bound_);
            held.push({
              pushed: record,
              rows: used_,
              record: holdingRecord,
              refs,
              names: new Set([
                ...refs,
                ...[...bound_, ...(record.held ?? [])].map(
                  ({ table, rowId }) => `${table}\u0000${rowId}`,
                ),
              ]),
              bytes: DocumentSize.value(entry),
            });
          }
          if (unheld !== undefined) {
            prepared.clear();
            await refuse(pushed, Heads.rejected(unheld.code), [], true, unheld.held);
            continue;
          }
          bound = Number.POSITIVE_INFINITY;
          const reference = Transport.run(Transport.module(pushed.functionName));
          const tailed = (): RunRequest["tails"] =>
            [...new Set(held.flatMap(({ refs }) => [...refs]))].flatMap((field) => {
              const tail = tails.get(field);
              return tail === undefined ? [] : [{ field, tail: tail.wire }];
            });
          const uses = new Map<string, number>();
          for (const { names } of held)
            for (const name of names) uses.set(name, (uses.get(name) ?? 0) + 1);
          const named = (): RunRequest["rows"] =>
            [...uses.keys()].flatMap((name) => gathered.get(name) ?? []);
          const carrying = (): NonNullable<RunRequest["chain"]> => {
            const met = new Set<string>();
            return records.flatMap((_, k) =>
              chained(at + k).flatMap((field) => {
                if (met.has(field)) return [];
                met.add(field);
                const held = leaves.get(field);
                return held === undefined || prepared.get(at + k)?.prior.get(field) !== held.at
                  ? []
                  : [{ field, value: held.value }];
              }),
            );
          };
          const run: RunRequest = {
            ...marked,
            deployment,
            replicaId,
            replicaRoot,
            ...(identity === undefined ? {} : { identity }),
            contractId: runtime.contractId,
            epoch,
            acked,
            written: [...written.values()],
            woken: [...woken].map(([field, job]) => ({ field, job })),
            named: lineages.known(),
            numbers: lineages.numbers,
            unmetered,
            room,
            bytes: LIMITS.functionResultBytes - result.bytes - result.largest,
            rows: named(),
            tails: tailed(),
            chain: carrying(),
            records: [],
          };
          const sizes = new Map([
            ...run.rows.map(
              (row) => [`${row.table}\u0000${row.rowId}`, DocumentSize.value(row)] as const,
            ),
            ...run.tails.map((tail) => [tail.field, DocumentSize.value(tail)] as const),
          ]);
          let over =
            DocumentSize.value([{ [Transport.FIELD]: run }]) +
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
          run.rows = named();
          run.tails = tailed();
          run.chain = carrying();
          formed += 1;
          const running = marks.now();
          const done: Ran = await ctx.runMutation(
            reference,
            { [Transport.FIELD]: run },
            { transactionLimits: limits },
          );
          marks.add("run", running);
          const after = Meter.usage(await meter.metrics());
          if (ran !== undefined)
            most = Meter.max(
              most,
              Meter.times(Meter.most({}, ran, after), 1 / Math.max(1, done.answers.length)),
            );
          ran = after;
          opened.count += done.contexts;
          costliest = Math.max(
            costliest,
            (opened.count - began) / Math.max(1, done.answers.length),
          );
          Transport.why(
            "run",
            at,
            records.length,
            done.answers.length,
            done.contexts,
            done.ended?.why ?? (done.refused === undefined ? "end" : "refused"),
          );
          for (const [k, replayed] of done.answers.entries()) {
            const record = held[k];
            if (record === undefined) break;
            learned(replayed);
            await settled(
              record.pushed,
              record.rows,
              replayed,
              await judged(record.record, replayed),
            );
          }
          heads?.unrun();
          const chain = new Chain(run.chain);
          for (const [k, record] of records.slice(0, done.answers.length).entries()) {
            chain.step(
              record,
              chain.bases(
                record,
                record.pushed.fields.map((field) =>
                  gathered.get(`${field.table}\u0000${field.rowId}`),
                ),
              ),
            );
            for (const field of chained(at + k))
              leaves.set(field, { value: chain.left(field), at: at + k });
          }
          for (let index = at; index < at + done.answers.length; index += 1) prepared.delete(index);
          if (done.refused !== undefined) prepared.clear();
          if (done.refused !== undefined) carried.set(at + done.refused.at, done.refused);
          at += done.answers.length - 1;
          continue;
        }
        shared = false;
        prepared.delete(at);
        const { record: holdingRecord, preparing } = await holding(pushed);
        if (preparing?.kind === "refused") {
          await refuse(pushed, Heads.rejected(preparing.code), [], true, preparing.held);
          continue;
        }
        const alone = marks.now();
        const replayed = Push.#answer(
          await ctx.runMutation(
            Transport.reference<"mutation">(pushed.functionName),
            {
              ...authored,
              [Transport.FIELD]: {
                replay: {
                  ...marked,
                  deployment,
                  replicaId,
                  replicaRoot,
                  ...(identity === undefined ? {} : { identity }),
                  contractId: runtime.contractId,
                  epoch,
                  acked,
                  seq: at + 1,
                  pushed: { ...rest, fields },
                  written: [...written.values()],
                  tails: [...refs].flatMap((field) => {
                    const tail = tails.get(field);
                    return tail === undefined ? [] : [{ field, tail: tail.wire }];
                  }),
                  woken: [...refs].flatMap((field) => {
                    const job = woken.get(field);
                    return job === undefined ? [] : [{ field, job }];
                  }),
                  named: lineages.known(),
                  numbers: lineages.numbers,
                  unmetered,
                  room: LIMITS.pushContexts - opened.count - LIMITS.settleContexts - births,
                  ...(preparing === undefined ? {} : { heads: [...preparing.held] }),
                },
              },
            },
            { transactionLimits: limits },
          ),
        );
        marks.add("alone", alone);
        counted(began, replayed);
        Transport.why("record", at, "alone");
        await settled(pushed, rows, replayed, await judged(holdingRecord, replayed));
      } catch (error) {
        if (Heads.unread(error)) throw error;
        heads?.unrun();
        const failing = failed ?? Runs.failed(error);
        if (failing !== undefined && failed === undefined) {
          Transport.why("rerun", at, failing.at);
          carried.set(at + failing.at, failing);
          bound = at + failing.at;
          at -= 1;
          continue;
        }
        Transport.why("error", at, shared && failing === undefined ? "shared" : "record");
        prepared.clear();
        const unadmitted = shared && failing === undefined ? Push.#unadmitted(error) : undefined;
        if (unadmitted !== undefined && unadmitted > pushed.counter) {
          bound = at + unadmitted - pushed.counter;
          at -= 1;
          continue;
        }
        if (unadmitted === pushed.counter) {
          await refuse(pushed, Runs.limited("a record its replica already answered"));
          continue;
        }
        const limit = failing === undefined ? await Runs.limit(meter, error) : failing.limit;
        if (shared && failing === undefined && (limit === undefined || at === 0)) throw error;
        if (limit !== undefined && at > 0) {
          cut = true;
          break;
        }
        opened.count =
          LIMITS.pushContexts - LIMITS.settleContexts - Math.ceil(born.size / LIMITS.arrayItems);
        await refuse(
          pushed,
          failing?.error ?? (await Runs.refusal(ctx, error, limit)),
          await this.#gone(guarded, fields, written),
        );
      }
    }
    const landed =
      (await heads?.log(({ table, rowId }) => written.has(`${table}\u0000${rowId}`), identity)) ??
      [];
    if (born.size > 0) {
      if (ran !== undefined) most = Meter.most(most, ran, await meter.used());
      ran = undefined;
      most = Meter.plus(most, Meter.times(folds, 1 / answers.length));
    }
    const left =
      LIMITS.pushContexts -
      opened.count -
      LIMITS.settleContexts -
      Math.ceil(born.size / LIMITS.arrayItems);
    const room = cut
      ? 0
      : Math.min(
          await Push.#room(meter, most, ran, Meter.plus(folds, hold), lookedMost, result),
          costliest === 0 ? LIMITS.arrayItems : Math.max(0, Math.floor(left / costliest)),
        );
    if (born.size > 0) await this.#born(guarded, meter, born);
    marks.add("call", calling);
    marks.line(
      "call",
      request.records.length,
      answers.length,
      opened.count,
      formed,
      room,
      cut ? "cut" : "end",
    );
    if (request.carried === true)
      return {
        answers: answers.map(({ outcome, readyThrough }) => ({ outcome, readyThrough, rows: [] })),
        room,
      };
    return { answers, room, ...(landed.length === 0 ? {} : { chunks: landed }) };
  }

  /**
   * {@link Members}: the caller's device row, once its key proves it holds its private half for
   * the caller's principal, which a row replayed under another principal's token does not.
   */
  private async list(ctx: Ctx, request: Extract<Request, { kind: "directory" }>): Promise<null> {
    const { replicaId, key, relay, proof } = request;
    if (ReplicaId.decode(replicaId) === undefined) throw Push.#replicaIdRefused();
    currentRuntime(request.runtime);
    const principal = (await Principal.open(ctx))?.key;
    if (principal === undefined) throw peerRefused("A signed-out device holds no directory row.");
    const held = new Uint8Array(key);
    const signed = new Hasher(Domain.DIRECTORY).text(principal).fixed(held).finish();
    if (held.length !== 32 || !(await Push.#proves(key, proof, signed.slice())))
      throw peerRefused("A device key's proof of possession does not hold.");
    await ctx.runMutation(this.installation.component.directory.write, {
      principal,
      key: Hex.encode(held),
      ...(relay === undefined ? {} : { relay }),
      replica: replicaId,
    });
    return null;
  }

  static async #proves(
    this: void,
    key: ArrayBuffer,
    proof: ArrayBuffer,
    message: Uint8Array<ArrayBuffer>,
  ): Promise<boolean> {
    const ed25519 = { name: "Ed25519" } as const;
    try {
      const held = await crypto.subtle.importKey("raw", key, ed25519, false, ["verify"]);
      return await crypto.subtle.verify(ed25519, held, proof, message);
    } catch {
      // A key that is no point on the curve proves nothing.
      return false;
    }
  }

  /**
   * {@link CarriedLaw}: a carried batch names no answer of the replica and holds no record with
   * files, uploads or held fields, whose call and fence are its author's device's.
   */
  static #carried(this: void, request: Batch): void {
    if (request.acked >= 0 || request.asked !== undefined)
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "A carried batch names no `acked` and asks no answers.",
      );
    if (
      request.held !== undefined ||
      request.records.some(
        ({ files, uploads, held }) =>
          files.length > 0 || uploads.length > 0 || (held?.length ?? 0) > 0,
      )
    )
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "A carried batch holds no record with files, uploads or held fields; its author pushes those.",
      );
  }

  /** {@link Verdicts}: the held verdicts up to the last one not applied, for a device reads an
   * absent one as applied. */
  static #verdicts(this: void, held: readonly HeldAnswer[]): HeldAnswer[] {
    const last = held.findLastIndex(({ verdict }) => verdict !== "applied");
    return held.slice(0, last + 1);
  }

  /** {@link Born} */
  async #born(ctx: Ctx, meter: Meter, born: ReadonlyMap<string, unknown>): Promise<void> {
    const { fields } = this.installation.component;
    const all = [...born].map(([field, kind]) => ({ field, kind }));
    try {
      for (let at = 0; at < all.length; at += LIMITS.arrayItems)
        await ctx.runMutation(
          fields.born,
          { fields: all.slice(at, at + LIMITS.arrayItems) },
          { transactionLimits: await meter.residual(Meter.SETTLE) },
        );
    } catch (error) {
      throw (await meter.refuse(error)) ?? error;
    }
  }

  /** {@link Carried}, {@link Snapshot} */
  static async #room(
    meter: Meter,
    most: Partial<Usage>,
    ran: Usage | undefined,
    held: Partial<Usage>,
    looked: number,
    result: { readonly bytes: number; readonly largest: number },
  ): Promise<number> {
    const metrics = await meter.metrics();
    const each = ran === undefined ? most : Meter.most(most, ran, Meter.usage(metrics));
    const line = Meter.plus(Push.#LATER, held);
    const need = Meter.max(Meter.plus(line, Meter.record(looked)), Meter.plus(line, each));
    if (Meter.short(metrics, need) !== undefined) return 0;
    const answered =
      result.largest === 0
        ? Number.POSITIVE_INFINITY
        : Math.floor((LIMITS.functionResultBytes - result.bytes) / result.largest);
    return Math.max(0, Math.min(LIMITS.arrayItems, answered, Meter.many(metrics, each, need) + 1));
  }

  /** {@link Collected}, {@link Snapshot}, {@link Room} */
  async #gone(
    ctx: Ctx,
    fields: readonly { table: string; rowId: string }[],
    written: ReadonlyMap<string, unknown>,
  ): Promise<Dropped[]> {
    const { kinds } = this.installation;
    const unwritten = [
      ...new Map(fields.map((row) => [`${row.table}\u0000${row.rowId}`, row])),
    ].flatMap(([key, row]) => (written.has(key) ? [] : [row]));
    if (unwritten.length === 0) return [];
    const standing = await Settle.stand(ctx, unwritten);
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

  #rows(pushed: Batch["records"][number]): Partial<Usage> {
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

  /** {@link RunsLaw} */
  static #unrun(
    this: void,
    pushed: Batch["records"][number],
    through: number,
    lineages: Lineages,
    manifest: Placements | undefined,
  ): string | undefined {
    if (pushed.counter <= through) return "answered";
    if (unplaced(manifest, pushed.functionName, "mutation") !== undefined) return "unplaced";
    if (Object.hasOwn(recordOf(pushed.args) ?? {}, Transport.FIELD)) return "reserved";
    if (pushed.oversize !== undefined) return "oversize";
    if (pushed.failed !== undefined) return "failed";
    if (pushed.files.length > 0) return "files";
    if (lineages.stray(pushed.fields) !== undefined) return "stray";
    if (lineages.asked([pushed.args, pushed.fields.map(({ rowId }) => rowId)], []) !== 0)
      return "asked";
    return undefined;
  }

  /** {@link Tail} */
  static #refs(
    this: void,
    fields: readonly { table: string; rowId: string; field: string }[],
  ): Set<string> {
    return new Set(fields.map(({ table, rowId, field }) => Lineage.ref(table, rowId, field)));
  }

  /** {@link Partitioned} */
  static #unbound(this: void): RecordAnswer {
    return { outcome: "unbound", readyThrough: -1, rows: [] };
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
    const { functionName } = request;
    assertReplicated(this.installation.manifest, functionName, "mutation");
    const authored = recordOf(request.args) ?? {};
    if (Object.hasOwn(authored, Transport.FIELD))
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `Embedded mutation argument ${Transport.FIELD} is reserved.`,
      );
    return await ctx.runMutation(Transport.reference<"mutation">(functionName), {
      ...authored,
      [Transport.FIELD]: { forward: {} },
    });
  }

  /** A record's answer as its replicated mutation returned it. */
  static #answer(this: void, value: unknown): Replayed {
    const answered = recordOf(value);
    if (typeof answered?.outcome !== "string" || !Array.isArray(answered.rows))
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
    const identity = (await Principal.open(ctx))?.key;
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

  /** {@link Seeded} */
  private async open(ctx: Ctx, request: Extract<Request, { kind: "open" }>): Promise<OpenAnswer> {
    currentRuntime(request.runtime);
    return { fields: await Settle.seed(ctx, this.installation, request.fields) };
  }

  /** `Held::carry` names each writer once, and a writer is a replica. */
  static #members(this: void, members: readonly string[]): void {
    if (new Set(members).size !== members.length)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "a push's held members repeat a writer");
    if (members.some((member) => ReplicaId.decode(member) === undefined))
      throw Push.#replicaIdRefused();
  }

  static #replicaIdRefused(this: void) {
    return hostedError(
      "EMBEDDED_INVALID_ARGUMENT",
      "Replica ID must be a nonzero lowercase 32-hex value.",
    );
  }
}
