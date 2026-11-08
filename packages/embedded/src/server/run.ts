import { getFunctionName } from "convex/server";
import type { GenericDataModel, GenericMutationCtx } from "convex/server";
import type { GenericId, Value } from "convex/values";

import { EntropyStream, withEntropy } from "../lib/entropy";
import { hostedError, inadmissible } from "../lib/error";
import { Limit } from "../lib/limit";
import { DocumentSize } from "../lib/size";
import { Slices } from "./slices";
import { LIMITS } from "../lib/limits";
import { Allocations } from "./allocation";
import { Meter, type Read } from "../component/meter";
import type { Carried } from "../component/uploads";
import { Bases } from "./bases";
import type { Counters, Join, Joined, JoinReplay, Replay } from "./batch";
import { Capture, memberKey } from "./capture";
import type { Held } from "./ledger";
import { applicationName, componentPath } from "./hosted";
import type { Installation } from "./installation";
import { assertReplicated, mutationCall, queryCall, replicatedRunQuery } from "./query";
import type { MutationCtx } from "./replicated";
import { type MutationRef, RevisionCapture } from "./revision";
import { Checkpoints } from "./checkpoints";
import type { Pending } from "../component/viewed";
import { Stored } from "./stored";
import { Transport } from "./transport";
import type { Collected, Snapshot } from "../../../../docs/spec/fields/log.yaml";
import type { Elsewhere, Provenance } from "../../../../docs/spec/files/upload.yaml";
import type { Run as RunLaw } from "../../../../docs/spec/mutations/replay.yaml";
import type { Join as JoinLaw, Serial, Unheld } from "../../../../docs/spec/mutations/nested.yaml";
import type { Made } from "../../../../docs/spec/mutations/revisions.yaml";
import type { Guarded } from "../../../../docs/spec/runtime/limits/transactions.yaml";

type Ctx = GenericMutationCtx<GenericDataModel>;
type MutationHandler = (ctx: MutationCtx, args: Record<string, unknown>) => unknown;

export interface Replayed {
  readonly replay: Replay;
  /** Each file the record carries as its device's run stored it, by ordinal. */
  readonly files: ReadonlyArray<Carried | null>;
}

/** {@link RunLaw} */
export class Run {
  static readonly #UNHELD: Held = { heads: async () => [], values: async () => [] };

  readonly capture: Capture;
  readonly source: Bases | undefined;
  readonly schedules: Allocations;
  readonly uploads: Allocations;
  readonly files: Stored;
  readonly revisions: RevisionCapture;
  readonly #stream: EntropyStream | undefined;
  readonly #time: number | undefined;
  /** Whether this run's flushes make its join, which it then closes; a joined run carries its caller's. */
  readonly #owns: boolean;
  #join: string | undefined;
  #joined = false;
  /** Whether the run replays a device's record, which a join its flush makes is admitted for. */
  readonly #replaying: boolean;
  /** What a joined run's caller carried of its record's replay, which its own nested calls carry. */
  readonly #replay: JoinReplay | undefined;
  /** {@link Snapshot} */
  readonly #before: Read;
  #joins: Read = Meter.UNREAD;
  #settling = false;
  #late: Error | undefined;
  /** {@link JoinLaw} */
  readonly #wrote = new Map<string, { table: string; rowId: string }>();
  #handed = false;
  #viewed = false;
  /** {@link Made} */
  readonly #checkpoints: Checkpoints;
  #held: boolean;

  constructor(
    private readonly ctx: Ctx,
    private readonly installation: Installation,
    private readonly replayed: Replayed | undefined,
    joining?: Join,
  ) {
    this.#owns = joining === undefined;
    this.#join = joining?.id;
    this.#replay = joining?.replay;
    this.#replaying = replayed !== undefined || joining?.replay !== undefined;
    this.#before = replayed?.replay.unmetered ?? joining?.unmetered ?? Meter.UNREAD;
    const replay = replayed?.replay;
    const hosting = async (table: string, field: string, value: Value) =>
      await this.capture.lineages.hosted(table, field, value);
    const join = joining?.id;
    const views =
      join === undefined || joining?.replay?.viewed !== true
        ? undefined
        : async (table: string, rowId: string) =>
            await ctx.runQuery(installation.component.replays.views, { id: join, table, rowId });
    this.source =
      replay !== undefined || joining?.replay !== undefined
        ? new Bases(
            ctx,
            installation,
            replay === undefined ? [] : Bases.named(replay.pushed.fields),
            replay?.written ?? [],
            hosting,
            async (table: string, field: string, value: Value, ref: string) =>
              await this.capture.lineages.lineage(table, field, value, ref),
            joining !== undefined,
            replay?.tails ?? [],
            views,
          )
        : undefined;
    this.capture = new Capture(ctx, installation, this.source, ctx.db);
    if (replay !== undefined) this.capture.lineages.hand(replay.named, replay.numbers);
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
    this.#checkpoints = new Checkpoints(pushed?.revisionCheckpoints ?? []);
    this.#held = joining?.replay?.checkpoints === true;
    const take = async ({ key, place }: Pending) => {
      if (pushed !== undefined && !this.#handed) return this.#checkpoints.take({ key, place });
      const id = this.#join;
      if (!this.#held || id === undefined) return undefined;
      const taken = await ctx.runMutation(installation.component.replays.take, {
        id,
        key,
        ...(place === undefined ? {} : { place }),
      });
      return taken ?? undefined;
    };
    const clock =
      clocked === undefined
        ? undefined
        : {
            take,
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
    };
  }

  /** Runs `handler` on `authored` with the run's `ctx`, a replay's on its device's clock and draws. */
  async handle(handler: MutationHandler, authored: Record<string, unknown>): Promise<unknown> {
    const args = await this.capture.lineages.bind(authored);
    const run = () => handler(this.#context(), args);
    if (this.#time === undefined || this.#stream === undefined) return await run();
    return await withEntropy(this.#time, this.#stream, run);
  }

  /**
   * Hands the join what a nested call wrote as it returns, answering the join and how far the run
   * counted: all its caller takes up of it.
   */
  async answer(): Promise<Pick<Joined, "id" | "embeddedJoined" | "wrote">> {
    await this.#settled();
    await this.#collect();
    await this.#flush();
    this.#refuse();
    return {
      ...(this.#join === undefined ? {} : { id: this.#join }),
      embeddedJoined: this.counters,
      wrote: [...this.#wrote.values()],
    };
  }

  /** {@link Collected} */
  async #collect(): Promise<void> {
    for (const dropped of this.capture.dropped.splice(0))
      await this.ctx.runMutation(this.installation.component.fields.collect, dropped);
  }

  /**
   * Takes back from the run's join everything its nested calls and it wrote, once its handler has
   * returned, so the run holds its whole ledger again; the join stays open until `close`.
   */
  async drain(): Promise<void> {
    await this.#settled();
    const id = this.#join;
    if (!this.#owns || id === undefined) return;
    const { rows, heads, effects } = await this.ctx.runQuery(
      this.installation.component.protocol.drain,
      { id },
    );
    await this.capture.ledger.absorb(rows, heads);
    this.schedules.absorb(effects.filter(({ kind }) => kind === "schedule"));
    this.uploads.absorb(effects.filter(({ kind }) => kind === "upload"));
    this.revisions.absorb(
      effects.flatMap(({ kind, ordinal, id: revId, checkpoint }) =>
        kind === "named" && checkpoint !== undefined ? [{ ordinal, id: revId, checkpoint }] : [],
      ),
    );
    this.#refuse();
  }

  /** Ends the run's join, which no nested call may join once the run's handler has returned. */
  async close(): Promise<void> {
    await this.capture.seat();
    await this.#collect();
    if (this.#owns && this.#join !== undefined) {
      await this.ctx.runMutation(this.installation.component.protocol.leave, { id: this.#join });
      this.#join = undefined;
    }
    this.#refuse();
  }

  /** {@link Serial}: a nested call the handler made once its run began to settle fails the run. */
  #refuse(): void {
    if (this.#late !== undefined) throw this.#late;
  }

  get joined(): boolean {
    return this.#joined;
  }

  get #standing(): Read {
    return Meter.more(this.#before, this.unmetered);
  }

  /** {@link Guarded}: a call of the handler's starts only while its metrics hold a call's load back. */
  async #guard(): Promise<void> {
    const metrics = await this.ctx.meta.getTransactionMetrics();
    Meter.held(Meter.spent(metrics, this.#standing), Meter.CALL);
  }

  /** {@link Snapshot} */
  get unmetered(): Read {
    const { lineages } = this.capture;
    const own = Meter.more(this.#joins, lineages.unmetered);
    return this.source === undefined ? own : Meter.more(this.source.unmetered, own);
  }

  /**
   * What the run wrote and made since the join last took it up, handed to the join, which the
   * first such flush makes.
   */
  async #flush(open = false): Promise<void> {
    const { rows, values, stamp } = this.capture.ledger.flush();
    for (const { table, rowId, plain, inserted } of rows)
      if (plain || inserted) this.#wrote.set(memberKey(table, rowId), { table, rowId });
    const effects = [
      ...this.schedules.flush().map((effect) => ({ kind: "schedule" as const, ...effect })),
      ...this.uploads.flush().map((effect) => ({ kind: "upload" as const, ...effect })),
      ...this.revisions.flush().map((effect) => ({ kind: "named" as const, ...effect })),
    ];
    const counters = this.counters;
    if (
      rows.length > 0 ||
      values.length > 0 ||
      effects.length > 0 ||
      (open && this.#join === undefined)
    ) {
      const reference = this.installation.component.protocol.flush;
      const path = componentPath(reference) ?? "protocol:flush";
      const replayed = this.#replaying;
      let first = true;
      for (const batch of this.#parts(path, { rows, stamp, effects }, values)) {
        this.#join = await this.ctx.runMutation(reference, {
          ...(this.#join === undefined ? {} : { id: this.#join }),
          replayed,
          flush: first
            ? { rows, ...batch, stamp, effects }
            : { rows: [], ...batch, stamp, effects: [] },
        });
        first = false;
      }
    }
    this.#hold(counters);
  }

  /** The flush's parts, each within a call's arguments, framed by the join as it stands. */
  *#parts<Held extends { value: unknown }>(
    path: string,
    first: { rows: unknown[]; stamp: number; effects: unknown[] },
    values: readonly Held[],
  ): Generator<{ values: Held[] }> {
    const frame = (rows: unknown[], effects: unknown[]) =>
      DocumentSize.value([
        {
          ...(this.#join === undefined ? {} : { id: this.#join }),
          replayed: this.#replaying,
          flush: { rows, values: [], stamp: first.stamp, effects },
        },
      ]);
    let used = frame(first.rows, first.effects);
    if (used > LIMITS.functionArgumentBytes)
      throw inadmissible("limitExceeded", Limit.arguments(path, used));
    let batch: { values: Held[] } = { values: [] };
    for (const value of values) {
      const size = DocumentSize.value(value);
      if (used + size > LIMITS.functionArgumentBytes) {
        yield batch;
        batch = { values: [] };
        used = frame([], []);
        if (used + size > LIMITS.functionArgumentBytes)
          throw inadmissible("limitExceeded", Limit.arguments(path, used + size));
      }
      batch.values.push(value);
      used += size;
    }
    yield batch;
  }

  /** From here on the join holds what the run wrote up to `counters` ({@link Unheld}). */
  #hold(counters: Counters): void {
    const id = this.#join;
    const { component } = this.installation;
    this.capture.ledger.hold(
      id === undefined || counters.flushes === 0
        ? Run.#UNHELD
        : {
            heads: async (rows) => {
              const out = [];
              for (const slice of Slices.of(rows, { id, rows: [] }))
                out.push(
                  ...(await this.ctx.runQuery(component.protocol.heads, { id, rows: slice })),
                );
              return out;
            },
            values: async (heads) => {
              const ids = heads.map((head) => head.id);
              const out: unknown[] = [];
              while (out.length < ids.length)
                for (const slice of Slices.of(ids.slice(out.length), { id, ids: [] })) {
                  const read = await this.ctx.runQuery(component.protocol.values, {
                    id,
                    ids: slice,
                  });
                  out.push(...read);
                  if (read.length < slice.length) break;
                }
              return out;
            },
          },
      counters,
    );
    this.schedules.hold(counters.schedules);
    this.uploads.hold(counters.uploads);
    this.files.hold(counters.files);
    this.revisions.hold(counters);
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
        getTransactionMetrics: () =>
          turn.after(async () =>
            Meter.spent(await ctx.meta.getTransactionMetrics(), this.#standing),
          ),
      },
      runQuery: queryCall((reference, args, options) => {
        if (applicationName(reference) !== undefined) this.#stream?.word();
        return this.capture.turn.queue(async () => {
          await this.#guard();
          return await queries(reference, args, options);
        });
      }),
      runMutation: mutationCall((reference, args) => {
        const path = componentPath(reference);
        if (path !== undefined)
          return turn.queue(async () => {
            await this.#guard();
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
   * device runs it ({@link JoinLaw}), once the run's call before it returned ({@link Serial}).
   */
  #nested(reference: MutationRef, args: Record<string, unknown>): Promise<unknown> {
    if (this.#settling)
      return Promise.reject(
        (this.#late ??= hostedError(
          "EMBEDDED_UNSUPPORTED",
          `ctx.runMutation(${getFunctionName(reference)}) was called after the mutation's handler returned and its nested calls settled.`,
        )),
      );
    const entropy = applicationName(reference) === undefined ? undefined : this.#stream?.word();
    try {
      assertReplicated(this.installation.manifest, reference, "mutation");
    } catch (error) {
      return Promise.reject(error);
    }
    this.#joined = true;
    return this.capture.turn.queue(async () => await this.#call(reference, args, entropy));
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
  ): Promise<unknown> {
    await this.#guard();
    await this.#hand();
    const counters = this.counters;
    const replay = this.#replay ?? this.#snapshot();
    const name = getFunctionName(reference);
    const carried = {
      ...args,
      [Transport.FIELD]: {
        join: {
          ...(this.#join === undefined ? {} : { id: this.#join }),
          counters,
          ...(replay === undefined ? {} : { replay }),
          ...(entropy === undefined ? {} : { entropy }),
          unmetered: this.#standing,
        },
      },
    };
    const size = DocumentSize.value([carried]);
    if (size > LIMITS.functionArgumentBytes)
      throw inadmissible("limitExceeded", Limit.arguments(name, size));
    let joined: Joined;
    try {
      joined = await this.ctx.runMutation(Transport.reference<"mutation">(name), carried);
    } catch (error) {
      this.capture.clearMaterialized();
      throw error;
    }
    const { id, embeddedJoined, value, refused, unmetered, wrote } = joined;
    this.capture.clearMaterialized(wrote);
    for (const row of wrote) this.#wrote.set(memberKey(row.table, row.rowId), row);
    this.#join = id;
    this.#joins = Meter.more(this.#joins, unmetered);
    this.#hold(embeddedJoined);
    if (refused !== undefined) throw hostedError("EMBEDDED_INVALID_ARGUMENT", refused);
    return value;
  }

  /** {@link JoinLaw} */
  async #hand(): Promise<void> {
    const pushed = this.#handed ? undefined : this.replayed?.replay.pushed;
    const views =
      pushed === undefined
        ? []
        : ((await this.source?.hand(
            async (table, rowId) => await this.capture.base(table, rowId),
          )) ?? []);
    const checkpoints = pushed === undefined ? [] : this.#checkpoints.pending;
    const handing = views.length > 0 || checkpoints.length > 0;
    await this.#flush(handing);
    const id = this.#join;
    if (handing && id !== undefined)
      await this.ctx.runMutation(this.installation.component.replays.hand, {
        id,
        views,
        checkpoints,
      });
    this.#viewed ||= views.length > 0;
    this.#held ||= checkpoints.length > 0;
    this.#handed ||= pushed !== undefined;
  }

  /** {@link JoinLaw}: what a nested call reads of a device's record, beside what its join holds. */
  #snapshot(): JoinReplay | undefined {
    const { replayed } = this;
    if (replayed === undefined) return undefined;
    const { pushed } = replayed.replay;
    return {
      counter: pushed.counter,
      mutationTime: pushed.mutationTime,
      randomSeed: pushed.randomSeed,
      files: [...replayed.files],
      viewed: this.#viewed,
      checkpoints: this.#held,
    };
  }
}
