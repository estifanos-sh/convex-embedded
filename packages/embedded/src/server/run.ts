import { getFunctionName } from "convex/server";
import type {
  GenericDataModel,
  GenericMutationCtx,
  TransactionLimits,
  TransactionMetrics,
} from "convex/server";
import { ConvexError, type GenericId } from "convex/values";

import { EntropyStream, withEntropy } from "../lib/entropy";
import { hostedError, inadmissible, vouched } from "../lib/error";
import { Clones } from "./clones";
import { Limit } from "../lib/limit";
import { DocumentSize } from "../lib/size";
import { LIMITS } from "../lib/limits";
import { Value } from "../client/value";
import { Hex } from "../lib/digest";
import { record } from "../lib/record";
import type { Usage } from "../lib/limit";
import { Allocations } from "./allocation";
import { Meter, type Opened, type Read } from "../component/meter";
import type { Bases } from "./bases";
import {
  type Counters,
  type Filed,
  type Join,
  type Joined,
  joinedValidator,
  type JoinReplay,
  mutationTransportValidator,
  type Step,
} from "./batch";
import { Crossed } from "./crossed";
import { memberKey } from "./capture";
import { type Owed, Recorder } from "./recorder";
import { Inserts } from "./inserts";
import { Views } from "./views";
import { applicationName, componentPath, installedPath } from "./hosted";
import type { Named } from "../component/sequenced/lineage";
import { Rows } from "../component/sequenced/dropped";
import type { Installation } from "./installation";
import { ensureReplicated, mutationCall, queryCall, replicatedRunQuery } from "./query";
import type { MutationCtx } from "./replicated";
import { type MutationRef, RevisionCapture } from "./revision";
import { Checkpoints } from "./checkpoints";
import { Frames } from "./frames";
import { Stored } from "./stored";
import { Opens } from "./opens";
import { Transport } from "./transport";
import type { Collected, Hold, Snapshot } from "../../../../docs/spec/fields/log.yaml";
import type { Elsewhere, Provenance } from "../../../../docs/spec/files/upload.yaml";
import type { Deployment, Owned, Run as RunLaw } from "../../../../docs/spec/mutations/replay.yaml";
import type { Framed, Seated, Serial } from "../../../../docs/spec/mutations/nested.yaml";
import type { Made } from "../../../../docs/spec/mutations/revisions.yaml";
import type { Opened as OpenedLaw } from "../../../../docs/spec/fields/sealed.yaml";
import type { Carried } from "../../../../docs/spec/mutations/admission.yaml";
import type { Members, Nested } from "../../../../docs/spec/runtime/meta.yaml";
import type { Guarded, Replay } from "../../../../docs/spec/runtime/limits/transactions.yaml";
import type { Forged } from "../../../../docs/spec/errors/codes.yaml";

type Ctx = GenericMutationCtx<GenericDataModel>;
type MutationHandler = (ctx: MutationCtx, args: Record<string, unknown>) => unknown;

export interface Replayed {
  readonly replay: Step;
  readonly files: readonly Filed[];
  readonly source: (capture: () => Recorder) => Bases;
}

/** {@link RunLaw} */
export class Run {
  readonly capture: Recorder;
  readonly source: Bases | undefined;
  readonly schedules: Allocations;
  readonly uploads: Allocations;
  readonly files: Stored;
  readonly revisions: RevisionCapture;
  readonly #stream: EntropyStream | undefined;
  readonly #time: number | undefined;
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
    this.capture = new Recorder(
      ctx,
      installation,
      this.source,
      ctx.db,
      replayed === undefined && joining === undefined ? new Views(installation) : undefined,
    );
    if (this.source !== undefined)
      this.capture.lineages.expect(
        this.source.rows.map(({ table, rowId }) => ({ table, id: rowId })),
      );
    this.#handed = joining?.named ?? [];
    this.capture.lineages.hand(this.#handed, joining?.numbers ?? []);
    const pushed = replay?.pushed;
    const inserts = pushed?.inserts ?? joined?.inserts;
    if (inserts !== undefined) this.capture.lineages.mint(inserts);
    const inserted = new Set(
      pushed === undefined || (pushed.held ?? []).length === 0
        ? []
        : new Inserts(pushed.inserts)
            .entries()
            .map(({ table, localId }) => memberKey(table, localId)),
    );
    this.#holds = [
      ...new Map(
        (pushed?.held ?? []).flatMap(({ table, rowId }) => {
          const row = memberKey(table, rowId);
          return inserted.has(row) ? [] : [[row, { table, rowId }] as const];
        }),
      ).values(),
    ];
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
    this.#time = clock?.mutationTime;
    this.#stream =
      clock === undefined
        ? undefined
        : joining?.entropy === undefined
          ? EntropyStream.seeded(clock.randomSeed)
          : new EntropyStream(joining.entropy);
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

  /** {@link Owned} */
  async handle(handler: MutationHandler, authored: Record<string, unknown>): Promise<unknown> {
    const args = await this.capture.lineages.bind(Value.clone(authored));
    const run = () => handler(this.#context(), args);
    const clones = new Clones();
    clones.open();
    try {
      if (this.#time === undefined || this.#stream === undefined) return await run();
      return await withEntropy(this.#time, this.#stream, run);
    } finally {
      clones.close();
    }
  }

  /** {@link Seated} */
  async answer(): Promise<Omit<Joined, "value" | "unmetered" | "refused">> {
    await this.#settled();
    await this.#collect();
    await this.capture.seat();
    await this.capture.flush();
    this.#refuse();
    const { rows, fields } = this.capture.ledger.answer;
    const { restores, admitted } = this.capture;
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
  #fail(error: Error): Error {
    if (this.opened.state.kind === "open") this.opened.state = { kind: "failed", error };
    return this.opened.state.error;
  }

  /** {@link Hold} */
  get joined(): boolean {
    return this.#joined;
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
    const stood = new Map<string, number>();
    for (const { table, id, stood: bytes } of owing) stood.set(memberKey(table, id), bytes);
    const held = new Map(rows.map((row) => [memberKey(row.table, row.rowId), row] as const));
    for (const [key, { table, rowId }] of held) {
      if (stood.has(key)) continue;
      const row = await this.capture.base(table, rowId);
      if (row !== null) stood.set(key, DocumentSize.value(row));
    }
    for (const { table, id, deleted } of this.capture.ledger.rows())
      if (deleted) stood.delete(memberKey(table, id));
    let bytesRead = 0;
    for (const bytes of stood.values()) bytesRead += bytes;
    return { documentsRead: stood.size, bytesRead };
  }

  /** {@link Guarded}, {@link Nested} */
  async #guard(called: unknown, handed?: TransactionLimits): Promise<TransactionMetrics> {
    const metrics = await this.ctx.meta.getTransactionMetrics();
    const spent = Meter.spent(metrics, this.#standing);
    const load = this.installation.loads.of(called);
    Meter.held(spent, Meter.plus(load, this.#owing()));
    if (handed !== undefined) Meter.held(Meter.handed(spent, handed), load);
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
    const views =
      (await this.source?.seat(async (table, rowId) => await this.capture.base(table, rowId))) ??
      [];
    await this.capture.seat(views);
    await this.capture.flush();
  }

  #hold(counters: Counters): void {
    this.schedules.hold(counters.schedules);
    this.uploads.hold(counters.uploads);
    this.files.hold(counters.files);
    this.revisions.hold(counters);
    this.opened.count = counters.contexts;
  }

  /** {@link Forged} */
  static readonly #draw = crypto.getRandomValues.bind(crypto);
  /** {@link Forged} */
  static readonly TOKEN = "embeddedToken";

  /** {@link Forged} */
  static #answered(this: void, error: unknown, token: string): unknown {
    const data = error instanceof ConvexError ? record(error.data) : undefined;
    if (data?.[Run.TOKEN] !== token) return error;
    const { [Run.TOKEN]: _token, ...refusal } = data;
    return vouched(new ConvexError(Value.check(refusal)));
  }

  /** {@link Forged} */
  #embedded<T>(reference: unknown, call: () => Promise<T>): Promise<T> {
    return this.capture.turn.queue(async () => {
      await this.#guard(reference);
      return await call().catch((error: unknown) => {
        throw vouched(error);
      });
    });
  }

  /** {@link Provenance}, {@link Elsewhere}, {@link Deployment} */
  #context(): MutationCtx {
    const { ctx, installation } = this;
    const { turn } = this.capture;
    const queries = replicatedRunQuery(
      installation,
      this.capture.lineages,
      (reference, args, options) => ctx.runQuery(reference, args, options),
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
          turn.after(async () =>
            Meter.less(
              Meter.spent(await ctx.meta.getTransactionMetrics(), this.#standing),
              this.#owing(),
            ),
          ),
      },
      runQuery: queryCall((reference, args, options) => {
        if (installedPath(reference) !== undefined)
          return this.#embedded(reference, () => ctx.runQuery(reference, args, options));
        const application = applicationName(reference) !== undefined;
        if (application) this.#stream?.word();
        const reads = application && options?.useStaleSnapshot !== true;
        return this.capture.turn.queue(async () => {
          if (reads) await this.#seat();
          if (reads) this.#joined = true;
          await this.#guard(reference);
          return await queries(reference, args, options);
        });
      }),
      runMutation: mutationCall((reference, args, options) => {
        const path = componentPath(reference);
        if (path !== undefined)
          return this.#embedded(reference, () => this.revisions.call(path, reference, args));
        if (installedPath(reference) !== undefined)
          return this.#embedded(reference, () => ctx.runMutation(reference, args, options));
        return this.#nested(reference, args, options?.transactionLimits);
      }),
      scheduler: {
        runAfter: (delay, reference, ...args) =>
          this.schedules.noted(turn.after(() => ctx.scheduler.runAfter(delay, reference, ...args))),
        runAt: (at, reference, ...args) =>
          this.schedules.noted(turn.after(() => ctx.scheduler.runAt(at, reference, ...args))),
        cancel: (id) => {
          this.#removed += 1;
          return turn.after(() => ctx.scheduler.cancel(id));
        },
      },
      open: (inputs: unknown, compute?: unknown) =>
        turn.after(() => this.opens.open(inputs, compute)),
      storage: {
        generateUploadUrl: () =>
          this.uploads.noted(turn.after(() => ctx.storage.generateUploadUrl())),
        getUrl: (id: GenericId<"_storage">) => turn.after(() => ctx.storage.getUrl(id)),
        getMetadata: (id: GenericId<"_storage">) => turn.after(() => ctx.storage.getMetadata(id)),
        get: (id: GenericId<"_storage">) => turn.after(() => ctx.storage.get(id)),
        store: (blob: Blob, options?: { sha256?: string }) =>
          turn.after(() => this.files.store(blob, options)),
        delete: (id: GenericId<"_storage">) => {
          this.#removed += 1;
          return turn.after(async () => {
            await ctx.storage.delete(id);
            await ctx.runMutation(installation.component.protocol.forget, { storageId: id });
          });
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
    if (this.opened.state.kind === "failed") return Promise.reject(this.opened.state.error);
    const entropy = application === undefined ? undefined : this.#stream?.word();
    try {
      ensureReplicated(this.installation.manifest, reference, "mutation");
    } catch (error) {
      return Promise.reject(error);
    }
    this.#joined = true;
    return this.capture.turn.queue(
      async () => await this.#call(reference, args, handed, entropy, key),
    );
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
    handed: TransactionLimits | undefined,
    entropy: number | undefined,
    key: string | undefined,
  ): Promise<unknown> {
    await this.#seat();
    const name = getFunctionName(reference);
    const transport = new Transport(name).reference<"mutation">();
    const metrics = await this.#guard(transport, handed);
    const standing = Meter.more(this.#standing, Run.#read(this.#owing()));
    const replay = this.#snapshot(key);
    const token = Hex.encode(Run.#draw(new Uint8Array(16)));
    const carried = {
      [Transport.ARGS]: args,
      [Transport.FIELD]: Crossed.encode(mutationTransportValidator(), {
        join: {
          token,
          counters: { ...this.counters, contexts: this.opened.count + 1 },
          ...(replay === undefined ? {} : { replay }),
          ...(entropy === undefined ? {} : { entropy }),
          unmetered: handed === undefined ? standing : Meter.budgeted(standing, metrics, handed),
          named: this.capture.lineages.given(args),
          numbers: this.capture.lineages.numbers,
          ...(this.#carried ? { carried: true as const } : {}),
        },
      }),
    };
    const size = DocumentSize.value([carried]);
    if (size > LIMITS.functionArgumentBytes)
      throw this.#fail(inadmissible("limitExceeded", Limit.arguments(name, size)));
    let joined: Joined;
    try {
      joined = Crossed.decode(
        joinedValidator(),
        handed === undefined
          ? await this.ctx.runMutation(transport, carried)
          : await this.ctx.runMutation(transport, carried, { transactionLimits: handed }),
      );
    } catch (error) {
      throw Run.#answered(error, token);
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
      value,
      refused,
      unmetered,
    } = joined;
    this.capture.admit(admitted ?? []);
    this.capture.lineages.hand(named, []);
    this.capture.clearMaterialized([...rows, ...fields]);
    this.capture.ledger.absorb(rows, fields, embeddedJoined);
    this.capture.forget(fields);
    this.capture.took(fields, restored ?? []);
    this.capture.hold(held);
    this.schedules.absorb(effects.filter(({ kind }) => kind === "schedule"));
    this.uploads.absorb(effects.filter(({ kind }) => kind === "upload"));
    this.revisions.absorb(
      effects.flatMap(({ kind, ordinal, id, checkpoint }) =>
        kind === "named" && checkpoint !== undefined ? [{ ordinal, id, checkpoint }] : [],
      ),
    );
    this.#checkpoints.drop(taken);
    this.#calls = Meter.more(this.#calls, unmetered);
    this.#hold(embeddedJoined);
    if (refused !== undefined) throw hostedError("EMBEDDED_INVALID_ARGUMENT", refused);
    return value;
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
