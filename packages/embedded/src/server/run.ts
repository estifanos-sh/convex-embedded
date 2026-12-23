import { getFunctionName } from "convex/server";
import { Loaded } from "../component/loaded";
import { UnitPlacement } from "../component/placing";
import { ReplicaName } from "../component/replicaname";
import { Room } from "../component/room";
import type {
  GenericDataModel,
  GenericMutationCtx,
  TransactionLimits,
  TransactionMetrics,
} from "convex/server";
import type { GenericId } from "convex/values";

import { EntropyStream } from "../lib/entropy";
import { caught, hostedError, inadmissible, mistaken, uncaught, vouched } from "../lib/error";
import { Clones } from "./clones";
import { Evaluation } from "./evaluation";
import { Limit } from "../lib/limit";
import { DocumentSize } from "../lib/size";
import { LIMITS } from "../lib/limits";
import { Value } from "../client/value";
import { delayed, due, handed } from "../runtime/context/scheduler";
import { argsOf, limited } from "../runtime/context/values";
import type { Usage } from "../lib/limit";
import { Allocations } from "./allocation";
import { Meter, type Opened, type Read } from "../component/meter";
import type { Bases } from "./bases";
import {
  type Counters,
  type Filed,
  type Join,
  type Joined,
  joinedCrossing,
  type JoinReplay,
  mutationTransportCrossing,
  type Step,
} from "./batch";
import { Rows as Keyed } from "../lib/rows";
import { type Owed, Recorder } from "./recorder";
import { Inserts } from "./inserts";
import { Views } from "./views";
import { applicationName, componentPath, installedPath, referencePath } from "./hosted";
import type { Named } from "../component/sequenced/lineage";
import { Rows } from "../component/sequenced/dropped";
import type { Installation } from "./installation";
import { ensureReplicated, mutationCall, queryCall, replicatedRunQuery } from "./query";
import type { MutationCtx } from "./replicated";
import { type MutationRef, RevisionCapture } from "./revision";
import { Checkpoints } from "./checkpoints";
import { Frames } from "./frames";
import { Stored } from "./stored";
import { Syscalls } from "./syscalls";
import { Opens } from "./opens";
import { Settles } from "./settles";
import { Transport } from "./transport";
import { Nest } from "./nest";
import { type Looked, Tally } from "./tally";
import { GET_SESSION } from "./session";
import type { Collected, Hold, Snapshot } from "../../../../docs/spec/fields/log.yaml";
import type { Snapped } from "./snapped";
import type { Overlay } from "./overlay";
import type { Elsewhere, Provenance } from "../../../../docs/spec/files/upload.yaml";
import type { Deployment, Owned, Run as RunLaw } from "../../../../docs/spec/mutations/replay.yaml";
import type { Framed, Seated, Serial } from "../../../../docs/spec/mutations/nested.yaml";
import type { Made } from "../../../../docs/spec/mutations/revisions.yaml";
import type { Opened as OpenedLaw } from "../../../../docs/spec/fields/sealed.yaml";
import type { Carried } from "../../../../docs/spec/mutations/admission.yaml";
import type { Members, Nested, Uncharged } from "../../../../docs/spec/runtime/meta.yaml";
import type { Guarded, Replay } from "../../../../docs/spec/runtime/limits/transactions.yaml";
import type { Forged } from "../../../../docs/spec/errors/codes.yaml";

type Ctx = GenericMutationCtx<GenericDataModel>;
type MutationHandler = (ctx: MutationCtx, args: unknown) => unknown;

/** docs/spec/sync/push.yaml, Refused */
export interface InPass {
  readonly snapped: Snapped;
  readonly standing: Overlay;
  readonly behind?: Behind | undefined;
}

/** docs/spec/sync/push.yaml, Refused; docs/spec/runtime/limits/transactions.yaml, Started */
export interface Behind {
  readonly kept: Partial<Usage>;
  readonly earlier: ReadonlyMap<string, Named>;
}

export interface Replayed {
  readonly replay: Step;
  readonly files: readonly Filed[];
  readonly source: (capture: () => Recorder) => Bases;
  readonly passing: InPass;
}

/** {@link RunLaw} */
export class Run {
  readonly capture: Recorder;
  readonly source: Bases | undefined;
  readonly schedules: Allocations;
  readonly uploads: Allocations;
  readonly files: Stored;
  readonly revisions: RevisionCapture;
  readonly #evaluation: Evaluation | undefined;
  readonly #replay: Omit<JoinReplay, "checkpoints" | "files"> | undefined;
  /** {@link Snapshot} */
  readonly #before: Read;
  #calls: Read = Meter.UNREAD;
  readonly #handed: readonly Named[];
  /** {@link Replay} */
  readonly #holds: readonly { table: string; rowId: string }[];
  /** {@link Serial} */
  #state: { kind: "open" } | { kind: "settled" } = { kind: "open" };
  #joined = false;
  #called = false;
  #alone = false;
  /** {@link Made} */
  readonly #checkpoints: Checkpoints;
  /** {@link Framed} */
  readonly #counted = new Map<string, number>();
  #removed = 0;
  /** {@link OpenedLaw} */
  readonly opens = new Opens();
  /** {@link Carried}, {@link Members} */
  readonly #carried: boolean;

  constructor(
    private readonly ctx: Ctx,
    private readonly installation: Installation,
    private readonly replayed: Replayed | undefined,
    joining?: Join,
    private readonly opened: Opened = { count: 0, state: { kind: "open" } },
  ) {
    this.#carried = replayed?.replay.carried === true || joining?.carried === true;
    const joined = joining?.replay;
    this.#replay =
      joined === undefined
        ? undefined
        : {
            counter: joined.counter,
            mutationTime: joined.mutationTime,
            randomSeed: joined.randomSeed,
            inserts: joined.inserts,
          };
    this.#before = joining?.unmetered ?? Meter.UNREAD;
    const replay = replayed?.replay;
    this.source = replayed?.source(() => this.capture);
    const placing =
      replay === undefined
        ? undefined
        : new UnitPlacement(
            ReplicaName.held(replay.replicaId).writer.hex,
            replay.pushed.counter,
            (replay.pushed.frames ?? []).flatMap(({ room, header }) => {
              const read = Room.read(room, header);
              return read === undefined ? [] : [{ room, bytes: read.bytes }];
            }),
          );
    this.capture = new Recorder(
      ctx,
      installation,
      this.source,
      ctx.db,
      replayed === undefined && joining === undefined ? new Views(installation) : undefined,
      placing,
      placing?.accounted === true || joining?.accounted === true,
      replayed?.passing.standing,
    );
    if (this.source !== undefined)
      this.capture.lineages.expect(
        this.source.rows.map(({ table, rowId }) => ({ table, id: rowId })),
      );
    this.#handed = joining?.named ?? [];
    this.capture.lineages.hand(this.#handed, joining?.numbers ?? [], joining?.deleted);
    const behind = replayed?.passing.behind;
    if (behind !== undefined) this.capture.lineages.after(behind.earlier);
    const pushed = replay?.pushed;
    const inserts = pushed?.inserts ?? joined?.inserts;
    if (inserts !== undefined) this.capture.lineages.mint(inserts);
    const inserted = new Keyed<true>();
    if (pushed !== undefined && (pushed.held ?? []).length > 0)
      for (const { table, localId } of new Inserts(pushed.inserts).entries())
        inserted.set(table, localId, true);
    this.#holds = Keyed.distinct(
      (pushed?.held ?? [])
        .filter(({ table, rowId }) => !inserted.has(table, rowId))
        .map(({ table, rowId }) => ({ table, rowId })),
    );
    this.schedules = new Allocations(
      pushed?.schedules ?? [],
      "Mutation produced missing, reordered, or unexpected scheduled functions.",
    );
    this.uploads = new Allocations(
      pushed?.uploads ?? [],
      "Mutation produced missing, reordered, or unexpected upload URLs.",
    );
    this.files = new Stored(ctx, replayed?.files ?? joining?.replay?.files ?? []);
    const clocked = pushed ?? joining?.replay;
    this.#checkpoints = new Checkpoints(
      pushed?.revisionCheckpoints ?? joining?.replay?.checkpoints ?? [],
    );
    const clock =
      clocked === undefined
        ? undefined
        : {
            take: async (pending: Parameters<Checkpoints["take"]>[0]) =>
              this.#checkpoints.take(pending),
            mutationTime: clocked.mutationTime,
            mutationId: String(clocked.counter),
            randomSeed: clocked.randomSeed,
          };
    this.revisions = new RevisionCapture(this.capture, ctx, installation, clock ?? null);
    this.#evaluation =
      clock === undefined
        ? undefined
        : new Evaluation(
            joining?.entropy === undefined
              ? EntropyStream.seeded(clock.randomSeed)
              : new EntropyStream(joining.entropy),
            clock.mutationTime,
          );
    if (joining !== undefined) this.#hold(joining.counters);
  }

  /** {@link Hold} */
  get removed(): number {
    return this.#removed;
  }

  get counters(): Counters {
    return {
      ...this.capture.ledger.counters,
      schedules: this.schedules.count,
      uploads: this.uploads.count,
      files: this.files.count,
      ...this.revisions.counters,
      contexts: this.opened.count,
    };
  }

  /** docs/spec/runtime/globals.yaml, Drawn */
  async evaluated<T>(body: () => T | Promise<T>): Promise<T> {
    return await (this.#evaluation?.run(body) ?? body());
  }

  /** {@link Owned} */
  async handle(handler: MutationHandler, authored: unknown): Promise<unknown> {
    const { bound: args } = await this.capture.lineages.bind({ bound: Value.clone(authored) });
    const clones = new Clones();
    const syscalls = new Syscalls(this.capture.turn);
    clones.open();
    syscalls.open();
    try {
      return await this.evaluated(() => handler(this.#context(), args));
    } catch (error) {
      throw uncaught(error);
    } finally {
      syscalls.close();
      clones.close();
    }
  }

  /** {@link Seated} */
  async answer(): Promise<Omit<Joined, "value" | "unmetered" | "refused">> {
    await this.#settled();
    this.#refuse();
    await this.#collect();
    await this.capture.seat();
    await this.capture.flush();
    this.#refuse();
    const { rows, fields } = this.capture.ledger.answer;
    const { restores, admitted, deferrals, cancels, priors } = this.capture;
    const loaded = (await Loaded.decode(this.ctx)?.delta()) ?? "";
    const refiled = this.capture.refiled();
    const enveloped = await this.capture.enveloped();
    return {
      embeddedJoined: this.counters,
      named: this.capture.lineages.learned(this.#handed),
      rows,
      fields,
      ...(restores.length === 0 ? {} : { restored: restores }),
      held: this.capture.held,
      effects: [
        ...this.schedules.answer().map((effect) => ({ kind: "schedule" as const, ...effect })),
        ...this.uploads.answer().map((effect) => ({ kind: "upload" as const, ...effect })),
        ...this.revisions.answer().map((effect) => ({ kind: "named" as const, ...effect })),
      ],
      taken: this.#checkpoints.taken,
      ...(admitted.length === 0 ? {} : { admitted }),
      ...(deferrals.length === 0 ? {} : { roots: deferrals }),
      ...(cancels.length === 0 ? {} : { cancelled: cancels }),
      ...(priors.length === 0 ? {} : { priors }),
      loaded,
      ...(this.files.claims.length === 0 ? {} : { files: this.files.claims }),
      ...(refiled.length === 0 ? {} : { refiled }),
      ...(enveloped.length === 0 ? {} : { enveloped }),
    };
  }

  /** {@link Collected} */
  async #collect(): Promise<void> {
    const rows = this.capture.dropped.splice(0);
    if (rows.length > 0)
      await this.ctx.runMutation(this.installation.component.fields.collect, {
        rows: Rows.encode(rows),
      });
  }

  /** {@link Serial} */
  async settle(rooted = true): Promise<void> {
    await this.#settled();
    this.#refuse();
    await this.capture.attached();
    if (rooted) await this.capture.rooted();
  }

  /** {@link Seated} */
  async close(): Promise<void> {
    await this.capture.seat([], true);
    await this.#collect();
    this.#refuse();
  }

  /** {@link Serial} */
  #refuse(): void {
    if (this.opened.state.kind === "failed") throw this.opened.state.error;
  }

  /** {@link Serial} */
  #fail(error: unknown): unknown {
    if (this.opened.state.kind === "open") this.opened.state = { kind: "failed", error };
    return this.opened.state.error;
  }

  /** {@link Hold} */
  get joined(): boolean {
    return this.#joined;
  }

  /** docs/spec/sync/push.yaml, Batch */
  get called(): boolean {
    return this.#called;
  }

  /** docs/spec/sync/push.yaml, Refused */
  get wrote(): boolean {
    return this.#called || this.#removed > 0 || this.files.count > 0 || this.uploads.count > 0;
  }

  /** docs/spec/sync/push.yaml, Refused */
  get alone(): boolean {
    return this.#alone;
  }

  /** docs/spec/sync/push.yaml, Refused */
  first(): void {
    if (this.replayed?.passing.behind === undefined) return;
    this.#alone = true;
    throw this.#fail(hostedError("EMBEDDED_INVARIANT", "a record goes first in its pass"));
  }

  get #standing(): Read {
    return Meter.more(this.#before, this.unmetered);
  }

  /** {@link Replay}, {@link Hold} */
  #owing(): Partial<Usage> {
    if (this.replayed === undefined) return {};
    const unread = this.#holds.filter(({ rowId }) => !this.capture.ledger.wrote(rowId)).length;
    return { databaseQueries: unread * LIMITS.heldRowIndexRanges };
  }

  /** {@link Replay} */
  async owe(
    owing: readonly Owed[],
    rows: readonly { table: string; rowId: string }[],
  ): Promise<void> {
    Meter.held(
      await this.ctx.meta.getTransactionMetrics(),
      Meter.plus(
        Meter.plus(this.#owing(), Recorder.unwritten(owing)),
        await this.#rewritten(owing, rows),
      ),
    );
  }

  /** {@link Hold}, {@link Snapshot} */
  async #rewritten(
    owing: readonly Owed[],
    rows: readonly { table: string; rowId: string }[],
  ): Promise<Partial<Usage>> {
    const stood = new Keyed<number>();
    for (const { table, id, stood: bytes } of owing) stood.set(table, id, bytes);
    for (const { table, rowId } of Keyed.distinct(rows)) {
      if (stood.has(table, rowId)) continue;
      const row = await this.capture.base(table, rowId);
      if (row !== null) stood.set(table, rowId, DocumentSize.value(row));
    }
    for (const { table, id, deleted } of this.capture.ledger.rows())
      if (deleted) stood.delete(table, id);
    let bytesRead = 0;
    for (const [, , bytes] of stood.entries()) bytesRead += bytes;
    return { documentsRead: stood.size, bytesRead };
  }

  /** {@link Guarded}, {@link Nested} */
  async #guard(called: unknown): Promise<TransactionMetrics> {
    const metrics = await this.ctx.meta.getTransactionMetrics();
    const spent = Meter.spent(metrics, this.#standing);
    const load =
      (await Loaded.decode(this.ctx)?.held(called)) ?? this.installation.loads.of(called);
    Meter.admit(spent, Meter.plus(load, this.#owing()));
    this.opened.covered?.add(Meter.module(called));
    return metrics;
  }

  /** {@link Replay} */
  static #read(this: void, owing: Partial<Usage>): Read {
    return {
      databaseQueries: owing.databaseQueries ?? 0,
      documentsRead: owing.documentsRead ?? 0,
      bytesRead: owing.bytesRead ?? 0,
    };
  }

  /** {@link Snapshot} */
  get unmetered(): Read {
    return this.source === undefined ? this.#calls : Meter.more(this.source.unmetered, this.#calls);
  }

  /** {@link Seated} */
  async #seat(): Promise<void> {
    try {
      await this.source?.stand();
      const views =
        (await this.source?.seat(async (table, rowId) => await this.capture.base(table, rowId))) ??
        [];
      await this.capture.seat(views);
      await this.capture.flush();
      await this.capture.join();
    } catch (error) {
      throw this.#fail(error);
    }
  }

  /** {@link Seated}, {@link Serial} */
  #start<T>(begin: () => Promise<T>): Promise<T> {
    return this.capture.turn.queue(async () => {
      this.#refuse();
      return await begin();
    });
  }

  /** docs/spec/runtime/limits/transactions.yaml, Carried */
  static #sent(
    reference: Parameters<typeof getFunctionName>[0],
    args: Record<string, unknown>,
  ): void {
    const size = DocumentSize.value([args]);
    if (size > LIMITS.functionArgumentBytes)
      throw inadmissible("limitExceeded", Limit.arguments(getFunctionName(reference), size));
  }

  #hold(counters: Counters): void {
    this.schedules.hold(counters.schedules);
    this.uploads.hold(counters.uploads);
    this.files.hold(counters.files);
    this.revisions.hold(counters);
    this.opened.count = counters.contexts;
  }

  /** {@link Forged}, {@link Uncharged} */
  #embedded<T>(reference: unknown, call: () => Promise<T>, stale = false): Promise<T> {
    return this.#start(async () => {
      if (!stale) await this.#guard(reference);
      return await call().catch((error: unknown) => {
        throw vouched(error);
      });
    });
  }

  /** {@link Deployment}, {@link Nested} */
  #installed<T, Options extends { readonly transactionLimits?: TransactionLimits }>(
    reference: unknown,
    options: Options | undefined,
    call: (options?: Options | { transactionLimits?: TransactionLimits }) => Promise<T>,
    stale = false,
    look?: Looked,
  ): Promise<T> {
    const { tally } = this.capture;
    const counted = tally !== undefined && referencePath(reference) !== referencePath(GET_SESSION);
    if (!counted) return this.#embedded(reference, () => call(options), stale);
    const held = () => {
      const limits = Tally.within(tally, options?.transactionLimits, stale);
      return call({ ...options, ...(limits === undefined ? {} : { transactionLimits: limits }) });
    };
    const act = () => (look === undefined ? tally.act(held) : tally.effect(held, look));
    return this.#embedded(reference, act, stale);
  }

  /** {@link Nested} */
  #scheduled<T>(reference: unknown, schedule: () => Promise<T>): Promise<T> {
    const { turn, tally } = this.capture;
    const name = applicationName(reference);
    if (name === undefined) {
      const target = typeof reference === "string" ? reference : referencePath(reference);
      if (target === undefined) return turn.act(schedule);
      return turn.effect(schedule, {
        most: target === reference ? 2 : 1,
        loads: target,
        read: async () => {
          tally?.add(await tally.apart(() => Settles.loads(this.ctx, target)));
        },
      });
    }
    return turn.after(async () => {
      const loaded = Loaded.decode(this.ctx);
      if (tally === undefined)
        return (await Promise.all([schedule(), Tally.loads(loaded, name)]))[0];
      await tally.load(loaded, name);
      return await schedule();
    });
  }

  /** {@link Provenance}, {@link Elsewhere}, {@link Deployment} */
  #context(): MutationCtx {
    const { ctx, installation } = this;
    const { turn, tally } = this.capture;
    const queries = replicatedRunQuery(
      installation,
      this.capture.lineages,
      (reference, args, options) => ctx.runQuery(reference, args, options),
      (reference, args, options, drawn) =>
        new Nest(ctx, this.capture).query(reference, args, options, drawn),
    );
    return {
      ...ctx,
      db: this.capture,
      meta: {
        ...ctx.meta,
        getRequestMetadata: async () => {
          const held = await ctx.meta.getRequestMetadata();
          return this.#carried ? { ...held, authToken: null, ip: null, userAgent: null } : held;
        },
        getTransactionMetrics: () =>
          turn.after(async () => {
            const metrics = Meter.less(
              Meter.spent(await ctx.meta.getTransactionMetrics(), this.#standing),
              this.#owing(),
            );
            const kept = this.replayed?.passing.behind?.kept;
            const held = kept === undefined ? metrics : Meter.less(metrics, kept);
            return Meter.shown(tally?.shown(held) ?? held);
          }),
      },
      runQuery: queryCall("mutation", this.#evaluation, (reference, args, options, drawn) => {
        const stale = options?.useStaleSnapshot === true;
        if (installedPath(reference) !== undefined)
          return this.#installed(
            reference,
            options,
            (given) => ctx.runQuery(reference, args, given),
            stale,
          );
        const application = applicationName(reference) !== undefined;
        const reads = application && !stale;
        return this.capture.turn.queue(async () => {
          this.#refuse();
          if (application) Run.#sent(reference, args);
          await this.capture.flush();
          if (reads) await this.#seat();
          if (reads) this.#joined = true;
          if (!stale)
            await this.#guard(
              application ? new Transport(getFunctionName(reference)).reference() : reference,
            );
          return await queries(reference, args, options, drawn);
        }, false);
      }),
      runMutation: mutationCall(async (reference, args, options) => {
        const path = componentPath(reference);
        if (path !== undefined) this.first();
        this.#called = true;
        if (path !== undefined)
          return await this.#embedded(reference, () => this.revisions.call(path, reference, args));
        const loads = installedPath(reference);
        if (loads !== undefined)
          return await this.#installed(
            reference,
            options,
            (given) => ctx.runMutation(reference, args, given),
            false,
            {
              most: Infinity,
              loads,
              read: async () =>
                await Reflect.apply(ctx.runQuery, ctx, [reference, {}]).catch(() => null),
            },
          );
        return await this.#nested(
          reference,
          args,
          limited(options?.transactionLimits).transactionLimits,
        );
      }),
      /** {@link Serial} */
      scheduler: {
        runAfter: async (delay, reference, ...args) => {
          const wait = delayed(delay);
          argsOf(args[0]);
          const job = handed(reference, args);
          return await this.schedules.noted(
            this.#scheduled(reference, () => ctx.scheduler.runAfter(wait, ...job)),
          );
        },
        runAt: async (at, reference, ...args) => {
          const when = due(at);
          const job = handed(reference, args);
          return await this.schedules.noted(
            this.#scheduled(reference, () => ctx.scheduler.runAt(when, ...job)),
          );
        },
        cancel: (id) => {
          this.#removed += 1;
          return turn.effect(() => ctx.scheduler.cancel(id), {
            most: 1,
            job: id,
            read: () => ctx.db.system.get(id).catch(() => null),
          });
        },
      },
      open: async (inputs: unknown, compute?: unknown) => {
        const taken = Value.clone(inputs);
        return await turn.after(() => this.opens.open(taken, compute));
      },
      storage: {
        generateUploadUrl: () =>
          this.uploads.noted(turn.after(() => ctx.storage.generateUploadUrl())),
        getUrl: (id: GenericId<"_storage">) => turn.act(() => ctx.storage.getUrl(id)),
        getMetadata: (id: GenericId<"_storage">) => turn.act(() => ctx.storage.getMetadata(id)),
        get: (id: GenericId<"_storage">) => turn.act(() => ctx.storage.get(id)),
        store: async (blob: Blob, options?: { sha256?: string }) => {
          const sha256 = options?.sha256;
          return await turn.after(() =>
            this.files.store(blob, sha256 === undefined ? undefined : { sha256 }),
          );
        },
        delete: (id: GenericId<"_storage">) => {
          this.#removed += 1;
          return turn.effect(
            async () => {
              await ctx.storage.delete(id);
              const forget = () =>
                ctx.runMutation(installation.component.protocol.forget, { storageId: id });
              await (tally?.apart(forget) ?? forget());
            },
            { most: 1, read: () => ctx.storage.getUrl(id).catch(() => null) },
          );
        },
      },
    };
  }

  /** {@link Seated}, {@link Serial}, {@link Nested} */
  #nested(
    reference: MutationRef,
    args: Record<string, unknown>,
    handed: TransactionLimits | undefined,
  ): Promise<unknown> {
    const application = applicationName(reference);
    const key = application === undefined ? undefined : this.#count(Frames.function(application));
    if (this.#state.kind === "settled")
      this.#fail(
        hostedError(
          "EMBEDDED_UNSUPPORTED",
          `ctx.runMutation(${getFunctionName(reference)}) was called after the mutation's handler returned and its nested calls settled.`,
        ),
      );
    const entropy = application === undefined ? undefined : this.#evaluation?.stream.word();
    try {
      ensureReplicated(this.installation.manifest, reference, "mutation");
    } catch (error) {
      return Promise.reject(caught(error));
    }
    return this.capture.turn.queue(async () => {
      this.#refuse();
      Run.#sent(reference, args);
      this.#joined = true;
      await this.capture.flush();
      return await this.#call(reference, args, handed, entropy, key);
    }, false);
  }

  /** {@link Framed} */
  #count(name: string): string {
    const index = this.#counted.get(name) ?? 0;
    this.#counted.set(name, index + 1);
    return Frames.key(name, index);
  }

  /** {@link Serial} */
  async #settled(): Promise<void> {
    await this.capture.turn.settle();
    if (this.#state.kind === "open") this.#state = { kind: "settled" };
  }

  async #call(
    reference: MutationRef,
    args: Record<string, unknown>,
    given: TransactionLimits | undefined,
    entropy: number | undefined,
    key: string | undefined,
  ): Promise<unknown> {
    const name = getFunctionName(reference);
    const { tally } = this.capture;
    await this.#seat();
    await tally?.load(Loaded.decode(this.ctx), name);
    const handed = Tally.within(tally, given, false);
    const limits = Tally.convex(handed);
    const transport = new Transport(name).reference<"mutation">();
    const metrics = await this.#guard(transport);
    const standing = Meter.more(this.#standing, Run.#read(this.#owing()));
    const replay = this.#snapshot(key);
    const token = Nest.token();
    const loaded = Loaded.decode(this.ctx);
    const modules = (await loaded?.mask()) ?? "";
    const naming = this.capture.lineages.given(args);
    const carried = {
      [Transport.ARGS]: args,
      [Transport.FIELD]: mutationTransportCrossing.encode({
        join: {
          token,
          ...(handed === undefined ? {} : { budget: handed }),
          ...(this.capture.watching ? { watched: true as const } : {}),
          ...(this.capture.accounted ? { accounted: true as const } : {}),
          counters: { ...this.counters, contexts: this.opened.count + 1 },
          ...(replay === undefined ? {} : { replay }),
          ...(entropy === undefined ? {} : { entropy }),
          unmetered: handed === undefined ? standing : Meter.budgeted(standing, metrics, limits),
          ...naming,
          named: [...this.#earlier(), ...naming.named],
          numbers: this.capture.lineages.numbers,
          ...(this.#carried ? { carried: true as const } : {}),
          loaded: modules,
        },
      }),
    };
    const size = DocumentSize.value([carried]);
    if (size > LIMITS.functionArgumentBytes)
      throw this.#fail(inadmissible("limitExceeded", Limit.arguments(name, size)));
    let joined: Joined;
    try {
      joined = joinedCrossing.decode(
        handed === undefined
          ? await this.ctx.runMutation(transport, carried)
          : await this.ctx.runMutation(transport, carried, {
              transactionLimits: limits,
            }),
      );
    } catch (error) {
      await loaded?.learned(Nest.loads(error, token));
      tally?.add(Nest.asked(error, token));
      throw Nest.answered(error, token, this.capture);
    }
    const {
      embeddedJoined,
      named,
      rows,
      fields,
      restored,
      held,
      effects,
      taken,
      admitted,
      roots,
      cancelled,
      loaded: learned,
      files,
      refiled,
      enveloped,
      value,
      refused,
      unmetered,
      read,
      units,
      priors,
      asked,
    } = joined;
    tally?.add(asked);
    this.capture.admit(admitted ?? []);
    this.capture.defers(roots ?? [], cancelled ?? []);
    this.capture.precede(priors ?? []);
    await loaded?.learned(learned);
    this.capture.watched(read ?? []);
    this.capture.lodge(
      units ?? [],
      rows.filter(({ deleted }) => deleted === true),
    );
    this.capture.lineages.hand(named, []);
    for (const { table, rowId, deleted } of rows)
      if (deleted === true) this.capture.lineages.deleted(table, rowId);
    await this.capture.joins(rows, enveloped ?? []);
    this.capture.clearMaterialized([...rows, ...fields]);
    this.capture.refiling(refiled ?? []);
    this.capture.ledger.absorb(rows, fields, embeddedJoined);
    this.capture.took(fields, restored ?? []);
    this.capture.hold(held);
    this.schedules.absorb(effects.filter(({ kind }) => kind === "schedule"));
    this.uploads.absorb(effects.filter(({ kind }) => kind === "upload"));
    this.files.absorb(files ?? []);
    this.revisions.absorb(
      effects.flatMap(({ kind, ordinal, id, checkpoint }) =>
        kind === "named" && checkpoint !== undefined ? [{ ordinal, id, checkpoint }] : [],
      ),
    );
    this.#checkpoints.drop(taken);
    this.#calls = Meter.more(this.#calls, unmetered);
    this.#hold(embeddedJoined);
    if (refused !== undefined) throw mistaken(refused);
    return value;
  }

  /** docs/spec/sync/push.yaml, Refused */
  #earlier(): Named[] {
    const earlier = this.replayed?.passing.behind?.earlier;
    return earlier === undefined
      ? []
      : [...earlier].flatMap(([id, named]) => (named.id === id ? [named] : []));
  }

  /** {@link Seated}, {@link Framed} */
  #snapshot(key: string | undefined): JoinReplay | undefined {
    const pushed = this.replayed?.replay.pushed;
    const clock =
      this.#replay ??
      (pushed === undefined
        ? undefined
        : {
            counter: pushed.counter,
            mutationTime: pushed.mutationTime,
            randomSeed: pushed.randomSeed,
            inserts: pushed.inserts,
          });
    return clock === undefined
      ? undefined
      : {
          ...clock,
          files: key === undefined ? [] : this.files.within(key),
          checkpoints: key === undefined ? [] : this.#checkpoints.within(key),
        };
  }
}
