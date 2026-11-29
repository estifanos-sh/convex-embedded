import { getFunctionName } from "convex/server";
import type { GenericDataModel, GenericMutationCtx } from "convex/server";
import type { GenericId, Value as ConvexValue } from "convex/values";

import { EntropyStream, withEntropy } from "../lib/entropy";
import { hostedError, inadmissible } from "../lib/error";
import { Limit } from "../lib/limit";
import { DocumentSize } from "../lib/size";
import { LIMITS } from "../lib/limits";
import { Value } from "../client/value";
import { Allocations } from "./allocation";
import { Meter, type Opened, type Read } from "../component/meter";
import { Bases } from "./bases";
import type { Counters, Filed, Join, Joined, JoinReplay, Replaying } from "./batch";
import { Capture } from "./capture";
import { applicationName, componentPath } from "./hosted";
import type { Named } from "../component/sequenced/lineage";
import { Rows } from "../component/sequenced/dropped";
import type { Handed } from "../component/sequenced/handed";
import type { Installation } from "./installation";
import { assertReplicated, mutationCall, queryCall, replicatedRunQuery } from "./query";
import type { MutationCtx } from "./replicated";
import { type MutationRef, RevisionCapture } from "./revision";
import { Checkpoints } from "./checkpoints";
import { Frames } from "./frames";
import { Stored } from "./stored";
import { Transport } from "./transport";
import type { Collected, Deferred, Snapshot } from "../../../../docs/spec/fields/log.yaml";
import type { Elsewhere, Provenance } from "../../../../docs/spec/files/upload.yaml";
import type { Owned, Run as RunLaw } from "../../../../docs/spec/mutations/replay.yaml";
import type { Framed, Seated, Serial } from "../../../../docs/spec/mutations/nested.yaml";
import type { Made } from "../../../../docs/spec/mutations/revisions.yaml";
import type { Carried } from "../../../../docs/spec/mutations/admission.yaml";
import type { Members } from "../../../../docs/spec/runtime/meta.yaml";
import type { Guarded } from "../../../../docs/spec/runtime/limits/transactions.yaml";

type Ctx = GenericMutationCtx<GenericDataModel>;
type MutationHandler = (ctx: MutationCtx, args: Record<string, unknown>) => unknown;

export interface Replayed {
  readonly replay: Replaying;
  /** Each file the record carries as its device's run stored it, by ordinal. */
  readonly files: readonly Filed[];
  /** {@link Runs} */
  readonly log?: () => Promise<ReadonlyMap<string, Handed>>;
}

/** {@link RunLaw} */
export class Run {
  readonly capture: Capture;
  readonly source: Bases | undefined;
  readonly schedules: Allocations;
  readonly uploads: Allocations;
  readonly files: Stored;
  readonly revisions: RevisionCapture;
  readonly #stream: EntropyStream | undefined;
  readonly #time: number | undefined;
  /** What a joined run's caller carried of its record's clock, which its own nested calls carry. */
  readonly #replay: Omit<JoinReplay, "checkpoints" | "files"> | undefined;
  /** {@link Snapshot} */
  readonly #before: Read;
  #calls: Read = Meter.UNREAD;
  readonly #handed: readonly Named[];
  #settling = false;
  #late: Error | undefined;
  #joined = false;
  /** {@link Made} */
  readonly #checkpoints: Checkpoints;
  /** {@link Framed}: how many times the run called each application mutation. */
  readonly #counted = new Map<string, number>();
  /** {@link Guarded}: the modules the handler called, whose later calls start free. */
  readonly #called = new Set<string>();
  /**
   * {@link Carried}: the record was pushed by another device than its author's, whose request
   * metadata is that device's, so the run answers it null ({@link Members}).
   */
  readonly #carried: boolean;

  constructor(
    private readonly ctx: Ctx,
    private readonly installation: Installation,
    private readonly replayed: Replayed | undefined,
    joining?: Join,
    private readonly opened: Opened = { count: 0 },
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
          };
    this.#before = replayed?.replay.unmetered ?? joining?.unmetered ?? Meter.UNREAD;
    const replay = replayed?.replay;
    this.source =
      replay === undefined
        ? undefined
        : new Bases(
            ctx,
            installation,
            Bases.named(replay.pushed.fields),
            (replay.pushed.held ?? []).map(({ table, rowId }) => ({ table, rowId })),
            replay.written,
            async (table: string, field: string, value: ConvexValue) =>
              await this.capture.lineages.hosted(table, field, value),
            (table: string, field: string, value: ConvexValue) =>
              this.capture.lineages.placed(table, field, value),
            (pairs) => this.capture.lineages.hand(pairs, []),
            async (table: string, rowId: string) => await this.capture.base(table, rowId),
            replay.tails,
            replay.pushed.inserts.flatMap(({ localId }) =>
              localId === undefined ? [] : [localId],
            ),
            replay.run,
            replayed?.log,
          );
    this.capture = new Capture(ctx, installation, this.source, ctx.db);
    if (replay !== undefined) this.capture.lineages.hand(replay.named, replay.numbers);
    if (this.source !== undefined)
      this.capture.lineages.expect(
        this.source.rows.map(({ table, rowId }) => ({ table, id: rowId })),
      );
    this.#handed = joining?.named ?? [];
    this.capture.lineages.hand(this.#handed, joining?.numbers ?? []);
    const pushed = replay?.pushed;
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

  /** How far the run and its nested calls have counted what they wrote and made. */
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

  /** Runs `handler` on `authored` with the run's `ctx`, a replay's on its device's clock and draws ({@link Owned}). */
  async handle(handler: MutationHandler, authored: Record<string, unknown>): Promise<unknown> {
    const args = await this.capture.lineages.bind(Value.clone(authored));
    const run = () => handler(this.#context(), args);
    if (this.#time === undefined || this.#stream === undefined) return await run();
    return await withEntropy(this.#time, this.#stream, run);
  }

  /**
   * {@link Seated}: what a nested call answers its caller as it returns, its writes seated: how far
   * it counted, the rows and fields it and its calls wrote, what each field held before its first
   * seat, their effects and the checkpoints they took.
   */
  async answer(): Promise<Omit<Joined, "value" | "unmetered" | "refused">> {
    await this.#settled();
    await this.#collect();
    await this.capture.seat();
    this.#refuse();
    const { rows, fields } = this.capture.ledger.answer;
    return {
      embeddedJoined: this.counters,
      named: this.capture.lineages.learned(this.#handed),
      rows,
      fields,
      held: this.capture.held,
      effects: [
        ...this.schedules.answer().map((effect) => ({ kind: "schedule" as const, ...effect })),
        ...this.uploads.answer().map((effect) => ({ kind: "upload" as const, ...effect })),
        ...this.revisions.answer().map((effect) => ({ kind: "named" as const, ...effect })),
      ],
      taken: this.#checkpoints.taken,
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

  /** {@link Serial}: the run's handler and every nested call it made have returned. */
  async settle(): Promise<void> {
    await this.#settled();
    this.#refuse();
  }

  /** Seats what the rows the run inserted do not hold, once its handler and its calls returned. */
  async close(): Promise<void> {
    await this.capture.seat([], true);
    await this.#collect();
    this.#refuse();
  }

  /** {@link Serial}: a nested call the handler made once its run began to settle fails the run. */
  #refuse(): void {
    const late = this.#late ?? this.opened.past;
    if (late !== undefined) throw late;
  }

  /** {@link Deferred} */
  get joined(): boolean {
    return this.#joined;
  }

  get #standing(): Read {
    return Meter.more(this.#before, this.unmetered);
  }

  /**
   * {@link Guarded}: the handler's first call of a module starts only while its metrics hold a
   * call's load back; its later calls of that module load nothing and start free. `called` is the
   * function the call reaches, a replicated mutation's transport, whose module the context's own
   * guard then counts checked.
   */
  async #guard(reference: unknown, called: unknown = reference): Promise<void> {
    const name = Meter.module(reference);
    if (this.#called.has(name)) return;
    const metrics = await this.ctx.meta.getTransactionMetrics();
    Meter.held(Meter.spent(metrics, this.#standing), Meter.CALL);
    this.#called.add(name);
    this.opened.loaded?.add(Meter.module(called));
  }

  /** {@link Snapshot} */
  get unmetered(): Read {
    return this.source === undefined ? this.#calls : Meter.more(this.source.unmetered, this.#calls);
  }

  /**
   * {@link Seated}: seats, before a nested call of the application's, what the run wrote since its
   * last, and at its first a record's views.
   */
  async #seat(): Promise<void> {
    const views =
      (await this.source?.seat(async (table, rowId) => await this.capture.base(table, rowId))) ??
      [];
    await this.capture.seat(views);
  }

  /** Counts on from `counters`, how far a nested call or the run's caller counted. */
  #hold(counters: Counters): void {
    this.schedules.hold(counters.schedules);
    this.uploads.hold(counters.uploads);
    this.files.hold(counters.files);
    this.revisions.hold(counters);
    this.opened.count = counters.contexts;
  }

  /** The run's mutation context, whose `ctx.storage.delete` forgets the bound upload ({@link Provenance}, {@link Elsewhere}). */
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
            Meter.spent(await ctx.meta.getTransactionMetrics(), this.#standing),
          ),
      },
      runQuery: queryCall((reference, args, options) => {
        const application = applicationName(reference) !== undefined;
        if (application) this.#stream?.word();
        return this.capture.turn.queue(async () => {
          if (application) await this.#seat();
          if (application && options?.useStaleSnapshot !== true) this.#joined = true;
          await this.#guard(reference);
          return await queries(reference, args, options);
        });
      }),
      runMutation: mutationCall((reference, args) => {
        const path = componentPath(reference);
        if (path !== undefined)
          return turn.queue(async () => {
            await this.#guard(reference);
            return await this.revisions.call(path, reference, args);
          });
        return this.#nested(reference, args);
      }),
      scheduler: {
        runAfter: (delay, reference, ...args) =>
          this.schedules.noted(turn.after(() => ctx.scheduler.runAfter(delay, reference, ...args))),
        runAt: (at, reference, ...args) =>
          this.schedules.noted(turn.after(() => ctx.scheduler.runAt(at, reference, ...args))),
        cancel: (id) => turn.after(() => ctx.scheduler.cancel(id)),
      },
      storage: {
        generateUploadUrl: () =>
          this.uploads.noted(turn.after(() => ctx.storage.generateUploadUrl())),
        getUrl: (id: GenericId<"_storage">) => turn.after(() => ctx.storage.getUrl(id)),
        getMetadata: (id: GenericId<"_storage">) => turn.after(() => ctx.storage.getMetadata(id)),
        get: (id: GenericId<"_storage">) => turn.after(() => ctx.storage.get(id)),
        store: (blob: Blob, options?: { sha256?: string }) =>
          turn.after(() => this.files.store(blob, options)),
        delete: (id: GenericId<"_storage">) =>
          turn.after(async () => {
            await ctx.storage.delete(id);
            await ctx.runMutation(installation.component.protocol.forget, { storageId: id });
          }),
      },
    };
  }

  /**
   * A nested call of an application mutation, which the manifest places as replicated: Convex runs
   * it as a subtransaction, joined to this run, on a generator this run's next draw seeds, as the
   * device runs it ({@link Seated}), once the run's call before it returned ({@link Serial}).
   */
  #nested(reference: MutationRef, args: Record<string, unknown>): Promise<unknown> {
    const application = applicationName(reference);
    const key = application === undefined ? undefined : this.#count(Frames.function(application));
    if (this.#settling)
      return Promise.reject(
        (this.#late ??= hostedError(
          "EMBEDDED_UNSUPPORTED",
          `ctx.runMutation(${getFunctionName(reference)}) was called after the mutation's handler returned and its nested calls settled.`,
        )),
      );
    const entropy = application === undefined ? undefined : this.#stream?.word();
    try {
      assertReplicated(this.installation.manifest, reference, "mutation");
    } catch (error) {
      return Promise.reject(error);
    }
    this.#joined = true;
    return this.capture.turn.queue(async () => await this.#call(reference, args, entropy, key));
  }

  /** {@link Framed} */
  #count(name: string): string {
    const index = this.#counted.get(name) ?? 0;
    this.#counted.set(name, index + 1);
    return Frames.key(name, index);
  }

  /** {@link Serial} */
  async #settled(): Promise<void> {
    const { turn } = this.capture;
    for (let last = turn.last; ; last = turn.last) {
      await last;
      if (last === turn.last) break;
    }
    this.#settling = true;
  }

  async #call(
    reference: MutationRef,
    args: Record<string, unknown>,
    entropy: number | undefined,
    key: string | undefined,
  ): Promise<unknown> {
    await this.#seat();
    const name = getFunctionName(reference);
    const transport = Transport.reference<"mutation">(name);
    await this.#guard(reference, transport);
    const replay = this.#snapshot(key);
    const carried = {
      ...args,
      [Transport.FIELD]: {
        join: {
          counters: { ...this.counters, contexts: this.opened.count + 1 },
          ...(replay === undefined ? {} : { replay }),
          ...(entropy === undefined ? {} : { entropy }),
          unmetered: this.#standing,
          ...(this.opened.room === undefined ? {} : { room: this.opened.room }),
          named: this.capture.lineages.given(args),
          numbers: this.capture.lineages.numbers,
          ...(this.#carried ? { carried: true as const } : {}),
        },
      },
    };
    const size = DocumentSize.value([carried]);
    if (size > LIMITS.functionArgumentBytes)
      throw (this.#late ??= inadmissible("limitExceeded", Limit.arguments(name, size)));
    let joined: Joined;
    try {
      joined = await this.ctx.runMutation(transport, carried);
    } catch (error) {
      this.capture.clearMaterialized();
      this.opened.past ??= Meter.past(error);
      throw error;
    }
    const { embeddedJoined, named, rows, fields, held, effects, taken, value, refused, unmetered } =
      joined;
    this.capture.lineages.hand(named, []);
    this.capture.clearMaterialized([...rows, ...fields]);
    this.capture.ledger.absorb(rows, fields, embeddedJoined);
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

  /**
   * {@link Seated}: what the run's nested call `key` reads of a device's record: its clock and seed,
   * and of its files and the checkpoints no call has taken, a restore's revision among them
   * (fields/log.yaml, Carrying), those the call and its own calls made ({@link Framed}).
   */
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
