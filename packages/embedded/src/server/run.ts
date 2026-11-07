import { getFunctionName } from "convex/server";
import type { GenericDataModel, GenericMutationCtx } from "convex/server";
import type { GenericId, Value } from "convex/values";

import { EntropyStream, withEntropy } from "../lib/entropy";
import { hostedError, inadmissible } from "../lib/error";
import { Limit } from "../lib/limit";
import { DocumentSize } from "../lib/size";
import { LIMITS } from "../lib/limits";
import { Allocations } from "./allocation";
import type { Counters } from "../component/joins";
import { Meter, type Read } from "../component/meter";
import { Tail } from "../component/sequenced/tail";
import type { Carried } from "../component/uploads";
import { Bases, type RecordField } from "./bases";
import type { Join, Joined, Replay } from "./batch";
import { Capture } from "./capture";
import { applicationName, componentPath } from "./hosted";
import type { Installation } from "./installation";
import { assertReplicated, mutationCall, queryCall, replicatedRunQuery } from "./query";
import type { MutationCtx } from "./replicated";
import { type MutationRef, RevisionCapture } from "./revision";
import { Stored } from "./stored";
import { Transport } from "./transport";
import type { Collected, Snapshot } from "../../../../docs/spec/fields/log.yaml";
import type { Elsewhere, Provenance } from "../../../../docs/spec/files/upload.yaml";
import type { Run as RunLaw } from "../../../../docs/spec/mutations/replay.yaml";
import type { Join as JoinLaw, Unheld } from "../../../../docs/spec/mutations/nested.yaml";

/** Every counter a join holds, which a run hands it again once any moved. */
const COUNTERS = [
  "order",
  "inserts",
  "schedules",
  "uploads",
  "files",
  "named",
  "checkpoint",
  "flushes",
] as const;

type Ctx = GenericMutationCtx<GenericDataModel>;
type MutationHandler = (ctx: MutationCtx, args: Record<string, unknown>) => unknown;

export interface Replayed {
  readonly replay: Replay;
  /** Each file the record carries as its device's run stored it, by ordinal. */
  readonly files: ReadonlyArray<Carried | null>;
}

/** What a nested call starts from: its caller's join, as the join answered it. */
export interface Joining extends Join {
  readonly counters: Counters;
  readonly replay?: {
    counter: number;
    fields: readonly RecordField[];
    mutationTime: number;
    randomSeed: string;
    files: ReadonlyArray<Carried | null>;
  };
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
  /** Whether this run opened its join, which it then closes; a joined run carries its caller's. */
  readonly #owns: boolean;
  #join: string | undefined;
  /** The counters as the join last held them. */
  #held: Counters;
  readonly #fields: readonly RecordField[];
  /** {@link Snapshot} */
  readonly #before: Read;
  #joins: Read = Meter.UNREAD;

  constructor(
    private readonly ctx: Ctx,
    private readonly installation: Installation,
    private readonly replayed: Replayed | undefined,
    joining?: Joining,
  ) {
    const { component } = installation;
    this.#owns = joining === undefined;
    this.#join = joining?.id;
    this.#before = replayed?.replay.unmetered ?? joining?.unmetered ?? Meter.UNREAD;
    const replay = replayed?.replay;
    const hosting = async (table: string, field: string, value: Value) =>
      await this.capture.lineages.hosted(table, field, value);
    this.#fields =
      replay !== undefined ? Bases.named(replay.pushed.fields) : (joining?.replay?.fields ?? []);
    this.source =
      replay !== undefined || joining?.replay !== undefined
        ? new Bases(
            ctx,
            installation,
            this.#fields,
            replay?.written ?? [],
            hosting,
            async (table: string, field: string, value: Value, ref: string) =>
              await this.capture.lineages.lineage(table, field, value, ref),
            joining !== undefined,
            replay?.tails ??
              (joining?.replay?.fields ?? []).flatMap(({ ref, tail }) =>
                tail === undefined ? [] : [{ field: ref, tail }],
              ),
            joining?.viewed,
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
    const carried = RevisionCapture.carried(pushed?.revisionCheckpoints ?? []);
    const id = joining?.id;
    const clock =
      pushed !== undefined
        ? {
            checkpoint: async (ordinal: number) => carried.get(ordinal),
            mutationTime: pushed.mutationTime,
            mutationId: String(pushed.counter),
            randomSeed: pushed.randomSeed,
          }
        : joining?.replay !== undefined && id !== undefined
          ? {
              checkpoint: async (ordinal: number) =>
                (await ctx.runQuery(component.protocol.checkpoint, { id, ordinal })) ?? undefined,
              mutationTime: joining.replay.mutationTime,
              mutationId: String(joining.replay.counter),
              randomSeed: joining.replay.randomSeed,
            }
          : undefined;
    this.revisions = new RevisionCapture(this.capture, ctx, installation, clock ?? null);
    this.#time = clock?.mutationTime;
    this.#stream =
      clock === undefined
        ? undefined
        : joining?.entropy === undefined
          ? EntropyStream.seeded(clock.randomSeed)
          : new EntropyStream(joining.entropy);
    this.#held = joining?.counters ?? this.counters;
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
   * Hands the join what a nested call wrote as it returns, answering how far the join counted:
   * all its caller takes up of it.
   */
  async answer(): Promise<Counters> {
    await this.#collect();
    await this.#flush();
    return this.counters;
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
  }

  /** Ends the run's join, which no nested call may join once the run's handler has returned. */
  async close(): Promise<void> {
    await this.capture.seat();
    await this.#collect();
    if (!this.#owns || this.#join === undefined) return;
    await this.ctx.runMutation(this.installation.component.protocol.leave, { id: this.#join });
    this.#join = undefined;
  }

  get joined(): boolean {
    return this.#join !== undefined;
  }

  /** {@link Snapshot} */
  get unmetered(): Read {
    const { lineages } = this.capture;
    const own = Meter.more(this.#joins, lineages.unmetered);
    return this.source === undefined ? own : Meter.more(this.source.unmetered, own);
  }

  /** What the run wrote and made since the join last took it up, handed to the join. */
  async #flush(): Promise<void> {
    const id = this.#join;
    if (id === undefined) return;
    const { rows, values: written, stamp } = this.capture.ledger.flush();
    const values = written;
    const effects = [
      ...this.schedules.flush().map((effect) => ({ kind: "schedule" as const, ...effect })),
      ...this.uploads.flush().map((effect) => ({ kind: "upload" as const, ...effect })),
      ...this.revisions.flush().map((effect) => ({ kind: "named" as const, ...effect })),
    ];
    const counters = this.counters;
    const moved = COUNTERS.some((counter) => counters[counter] !== this.#held[counter]);
    if (rows.length > 0 || values.length > 0 || effects.length > 0 || moved) {
      const path = componentPath(this.installation.component.protocol.flush) ?? "protocol:flush";
      let first = true;
      for (const batch of Run.#parts(path, id, { rows, stamp, effects, counters }, values)) {
        await this.ctx.runMutation(this.installation.component.protocol.flush, {
          id,
          flush: first
            ? { rows, ...batch, stamp, effects, counters }
            : { rows: [], ...batch, stamp, effects: [], counters },
        });
        first = false;
      }
    }
    this.#hold(counters);
  }

  static *#parts<Held extends { value: unknown }>(
    this: void,
    path: string,
    id: string,
    first: { rows: unknown[]; stamp: number; effects: unknown[]; counters: Counters },
    values: readonly Held[],
  ): Generator<{ values: Held[] }> {
    const frame = (rows: unknown[], effects: unknown[]) =>
      DocumentSize.value([
        {
          id,
          flush: {
            rows,
            values: [],
            stamp: first.stamp,
            effects,
            counters: first.counters,
          },
        },
      ]);
    const rest = frame([], []);
    let used = frame(first.rows, first.effects);
    if (used > LIMITS.functionArgumentBytes)
      throw inadmissible("limitExceeded", Limit.arguments(path, used));
    let batch: { values: Held[] } = { values: [] };
    for (const value of values) {
      const size = DocumentSize.value(value);
      if (used + size > LIMITS.functionArgumentBytes) {
        yield batch;
        batch = { values: [] };
        used = rest;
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
    if (id === undefined) return;
    const { component } = this.installation;
    this.capture.ledger.hold(
      {
        heads: async (rows) => {
          if (counters.flushes === 0) return [];
          const width = LIMITS.arrayItems;
          const out = [];
          for (let at = 0; at < rows.length; at += width)
            out.push(
              ...(await this.ctx.runQuery(component.protocol.heads, {
                id,
                rows: rows.slice(at, at + width),
              })),
            );
          return out;
        },
        values: async (heads) => {
          const ids = heads.map((head) => head.id);
          const out: unknown[] = [];
          while (out.length < ids.length)
            out.push(
              ...(await this.ctx.runQuery(component.protocol.values, {
                id,
                ids: ids.slice(out.length, out.length + LIMITS.arrayItems),
              })),
            );
          return out;
        },
      },
      counters,
    );
    this.schedules.hold(counters.schedules);
    this.uploads.hold(counters.uploads);
    this.files.hold(counters.files);
    this.revisions.hold(counters);
    this.#held = counters;
  }

  /** The run's mutation context, whose `ctx.storage.delete` forgets the bound upload ({@link Provenance}, {@link Elsewhere}). */
  #context(): MutationCtx {
    const { ctx, installation } = this;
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
        getTransactionMetrics: async () =>
          Meter.spent(
            await ctx.meta.getTransactionMetrics(),
            Meter.more(this.#before, this.unmetered),
          ),
      },
      runQuery: queryCall(async (reference, args, options) => {
        if (applicationName(reference) !== undefined) this.#stream?.word();
        return await queries(reference, args, options);
      }),
      runMutation: mutationCall(async (reference, args) => {
        const path = componentPath(reference);
        return path === undefined
          ? await this.#nested(reference, args)
          : await this.revisions.call(path, reference, args);
      }),
      scheduler: {
        runAfter: (delay, reference, ...args) =>
          this.schedules.noted(ctx.scheduler.runAfter(delay, reference, ...args)),
        runAt: (at, reference, ...args) =>
          this.schedules.noted(ctx.scheduler.runAt(at, reference, ...args)),
        cancel: (id) => ctx.scheduler.cancel(id),
      },
      storage: {
        generateUploadUrl: () => this.uploads.noted(ctx.storage.generateUploadUrl()),
        getUrl: (id: GenericId<"_storage">) => ctx.storage.getUrl(id),
        getMetadata: (id: GenericId<"_storage">) => ctx.storage.getMetadata(id),
        get: (id: GenericId<"_storage">) => ctx.storage.get(id),
        store: (blob: Blob, options?: { sha256?: string }) => this.files.store(blob, options),
        delete: async (id: GenericId<"_storage">) => {
          await ctx.storage.delete(id);
          await ctx.runMutation(installation.component.protocol.forget, { storageId: id });
        },
      },
    };
  }

  /**
   * A nested call of an application mutation, which the manifest places as replicated: Convex runs
   * it as a subtransaction, joined to this run, on a generator this run's next draw seeds, as the
   * device runs it ({@link JoinLaw}).
   */
  async #nested(reference: MutationRef, args: Record<string, unknown>): Promise<unknown> {
    const entropy = applicationName(reference) === undefined ? undefined : this.#stream?.word();
    assertReplicated(this.installation.manifest, reference, "mutation");
    this.#join ??= await this.#open();
    await this.#flush();
    try {
      const { embeddedJoined, value, refused, unmetered, ...up }: Joined =
        await this.ctx.runMutation(Transport.reference<"mutation">(getFunctionName(reference)), {
          ...args,
          [Transport.FIELD]: {
            join: {
              id: this.#join,
              ...(entropy === undefined ? {} : { entropy }),
              unmetered: Meter.more(this.#before, this.unmetered),
              viewed: this.source?.viewed ?? [],
            },
          },
        });
      this.#joins = Meter.more(this.#joins, unmetered);
      this.#hold(embeddedJoined);
      this.source?.joined(up);
      if (refused !== undefined) throw hostedError("EMBEDDED_INVALID_ARGUMENT", refused);
      return value;
    } finally {
      this.capture.clearMaterialized();
    }
  }

  async #open(): Promise<string> {
    const { replayed } = this;
    const counters = this.counters;
    const replay =
      replayed === undefined
        ? undefined
        : {
            counter: replayed.replay.pushed.counter,
            fields: this.#fields.map(({ table, rowId, field, ref, after, row, ranged }) => {
              const tail = this.source?.tails.find((held) => held.field === ref)?.tail;
              return {
                table,
                rowId,
                field,
                ref,
                after,
                ranged,
                ...(row === undefined ? {} : { row }),
                ...(tail === undefined ? {} : { tail: Tail.decode(tail).own }),
              };
            }),
            mutationTime: replayed.replay.pushed.mutationTime,
            randomSeed: replayed.replay.pushed.randomSeed,
            files: [...replayed.files],
            checkpoints: replayed.replay.pushed.revisionCheckpoints.filter(
              ({ ordinal }) => ordinal >= counters.checkpoint,
            ),
          };
    const id = await this.ctx.runMutation(this.installation.component.protocol.join, {
      counters: this.#held,
      ...(replay === undefined ? {} : { replay }),
    });
    return id;
  }

  /** The join a nested call carries, as its caller's transaction holds it; refused otherwise. */
  static async admit(
    this: void,
    ctx: Ctx,
    installation: Installation,
    join: Join,
  ): Promise<Joining> {
    const held = await ctx.runQuery(installation.component.protocol.joined, { id: join.id });
    if (held !== null) return { ...join, ...held };
    throw hostedError(
      "EMBEDDED_INVALID_ARGUMENT",
      `${Transport.FIELD} names a join no replicated mutation's run holds.`,
    );
  }
}
