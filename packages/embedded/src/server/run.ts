import { getFunctionName } from "convex/server";
import type { GenericDataModel, GenericMutationCtx } from "convex/server";
import type { GenericId, Value } from "convex/values";

import { EntropyStream, withEntropy } from "../lib/entropy";
import { hostedError, inadmissible } from "../lib/error";
import { Limit } from "../lib/limit";
import { DocumentSize } from "../lib/size";
import { LIMITS } from "../lib/limits";
import { Writer } from "../sequence/id";
import type { Record as SequencedRecord } from "../sequence/op";
import { Allocations } from "./allocation";
import type { Counters } from "../component/joins";
import type { Carried } from "../component/uploads";
import type { Read, Rows } from "../component/sequenced/answers";
import { Bases, type Wanted } from "./bases";
import { Deltas } from "./delta";
import type { Join, Joined, Replay } from "./batch";
import { Capture } from "./capture";
import { Heads } from "./heads";
import type { Head } from "./ledger";
import { applicationName, componentPath } from "./hosted";
import type { Installation } from "./installation";
import { assertReplicated, mutationCall, queryCall, replicatedRunQuery } from "./query";
import type { MutationCtx } from "./replicated";
import { type MutationRef, RevisionCapture } from "./revision";
import { Stored } from "./stored";
import { Transport } from "./transport";
import type { Elsewhere, Provenance } from "../../../../docs/spec/files/upload.yaml";
import type { Run as RunLaw } from "../../../../docs/spec/mutations/replay.yaml";
import type { Join as JoinLaw } from "../../../../docs/spec/mutations/nested.yaml";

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

/** A device's record, as its replay carries it and its bytes decode. */
export interface Replayed {
  readonly replay: Replay;
  readonly record: SequencedRecord;
  /** Each file the record carries as its device's run stored it, by ordinal. */
  readonly files: ReadonlyArray<Carried | null>;
}

/** What a nested call starts from: its caller's join, as the join answered it. */
export interface Joining extends Join {
  readonly counters: Counters;
  readonly replay?: {
    counter: number;
    mutationTime: number;
    randomSeed: string;
    files: ReadonlyArray<Carried | null>;
  };
}

/**
 * One run of a replicated mutation's handler on the deployment ({@link RunLaw}): the
 * capture its `ctx.db` writes through, the `B` its collaborative reads stand on, the scheduled
 * functions, upload URLs and revisions it makes, and, for a device's record, the replay's clock
 * and draws. A nested call of another replicated mutation is Convex's own `runMutation`, a
 * subtransaction that commits or rolls back with what it wrote; it joins this run through rows
 * of the component only this run's transaction holds (`component/joins.ts`): the run hands them
 * what it wrote since its last nested call before each, the nested call reads what it reads of
 * them and hands them what it wrote as it returns, so a call carries and answers only the join's
 * id and counters, and the record compiles and settles every write the caller and its nested calls
 * made. A call that throws rolls back what it handed the join, so the run goes on as it was.
 */
export class Run {
  readonly capture: Capture;
  readonly source: Bases;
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

  constructor(
    private readonly ctx: Ctx,
    private readonly installation: Installation,
    private readonly replayed: Replayed | undefined,
    joining?: Joining,
  ) {
    const { component } = installation;
    this.#owns = joining === undefined;
    this.#join = joining?.id;
    const replay = replayed?.replay;
    const record = replayed?.record;
    const fetch = async (rows: Rows) => {
      const from = this.#ahead();
      const named =
        "join" in from
          ? await ctx.runQuery(component.sequencer.bound, { rows, join: from.join })
          : from.bases.map(({ ref }) => ref);
      const heads = await ctx.runQuery(
        component.sequencer.standing,
        { rows, named },
        { useStaleSnapshot: true },
      );
      return await ctx.runQuery(component.sequencer.ahead, { rows, from, heads });
    };
    const joined = async (wanted: Wanted): Promise<Read> => {
      const id = this.#join;
      const out: Read = [];
      for (let rest = wanted; id !== undefined && rest.length > 0;) {
        const read = await ctx.runQuery(component.protocol.bases, { id, rows: rest });
        const last = read.at(-1);
        if (last === undefined) break;
        out.push(...read);
        rest = rest.slice(
          rest.findIndex(({ table, rowId }) => table === last.table && rowId === last.rowId) + 1,
        );
      }
      return out;
    };
    const hosting = async (table: string, field: string, value: Value) =>
      await this.capture.lineages.hosted(table, field, value);
    this.source =
      replay !== undefined
        ? new Bases(installation, fetch, hosting, replay.ahead, joined)
        : joining?.replay !== undefined
          ? new Bases(installation, fetch, hosting, [], joined)
          : new Bases(
              installation,
              (rows) => ctx.runQuery(component.sequencer.hosted, { rows }),
              hosting,
              [],
              joined,
            );
    this.capture = new Capture(
      ctx,
      installation,
      undefined,
      this.source,
      ctx.db,
      false,
      ctx.runQuery,
    );
    if (replay !== undefined) this.capture.lineages.hand(replay.named);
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
      pushed !== undefined && record !== undefined
        ? {
            checkpoint: async (ordinal: number) => carried.get(ordinal),
            mutationTime: pushed.mutationTime,
            mutationId: String(record.counter),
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
    await this.#flush();
    return this.counters;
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
    if (!this.#owns || this.#join === undefined) return;
    await this.ctx.runMutation(this.installation.component.protocol.leave, { id: this.#join });
    this.#join = undefined;
  }

  /**
   * Where a read of `B` finds the record and its bases: the run's join, once it opened one or
   * joined its caller's, else its replay.
   */
  #ahead() {
    return this.#join === undefined ? this.#record() : { join: this.#join };
  }

  /** The record's writer, clock and bases, as a read of `B` takes them. */
  #record() {
    const { replayed } = this;
    if (replayed === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "A hosted run reads no record's B.");
    const { replay, record } = replayed;
    return {
      writer: Writer.replica(replay.replicaId).bytes.slice().buffer,
      bases: replay.pushed.bases,
      since: record.since,
      counter: record.counter,
    };
  }

  /** What the run wrote and made since the join last took it up, handed to the join. */
  async #flush(): Promise<void> {
    const id = this.#join;
    if (id === undefined) return;
    const { rows, values: written, stamp } = this.capture.ledger.flush();
    const bases = this.source.hand(this.#owns);
    // A value goes as its edit of the `B` the run already holds, which every run of the join
    // reads alike; one whose `B` it has not read goes whole rather than reading it for this. An
    // edit no shorter than the value goes whole too: a device bounds what its join stores of a
    // value by the value's own JSON (`Replay`, `crates/kernel/src/handlers/meter.rs`).
    const values = written.map((value) => {
      const held = this.source.held(value.table, value.rowId, value.field);
      if (held === undefined) return value;
      const edit = Deltas.of(this.source.rendered(held), value.value);
      return Deltas.bytes(edit) < Deltas.bytes(value.value)
        ? { ...value, value: edit, edit: true as const }
        : value;
    });
    const effects = [
      ...this.schedules.flush().map((effect) => ({ kind: "schedule" as const, ...effect })),
      ...this.uploads.flush().map((effect) => ({ kind: "upload" as const, ...effect })),
      ...this.revisions.flush().map((effect) => ({ kind: "named" as const, ...effect })),
    ];
    const counters = this.counters;
    const moved = COUNTERS.some((counter) => counters[counter] !== this.#held[counter]);
    if (rows.length > 0 || values.length > 0 || bases.length > 0 || effects.length > 0 || moved) {
      const path = componentPath(this.installation.component.protocol.flush) ?? "protocol:flush";
      let first = true;
      for (const batch of Run.#parts(path, id, { rows, stamp, effects, counters }, values, bases)) {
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

  static *#parts<Value extends { value: unknown }>(
    this: void,
    path: string,
    id: string,
    first: { rows: unknown[]; stamp: number; effects: unknown[]; counters: Counters },
    values: readonly Value[],
    bases: Read,
  ): Generator<{ values: Value[]; bases: Read }> {
    const frame = (rows: unknown[], effects: unknown[]) =>
      DocumentSize.value([
        {
          id,
          flush: {
            rows,
            values: [],
            bases: [],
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
    let batch: { values: Value[]; bases: Read } = { values: [], bases: [] };
    const items = [
      ...values.map((value) => ({ value, base: undefined })),
      ...bases.map((base) => ({ value: undefined, base })),
    ];
    for (const { value, base } of items) {
      const size = DocumentSize.value(value ?? base);
      if (used + size > LIMITS.functionArgumentBytes) {
        yield batch;
        batch = { values: [], bases: [] };
        used = rest;
        if (used + size > LIMITS.functionArgumentBytes)
          throw inadmissible("limitExceeded", Limit.arguments(path, used + size));
      }
      if (value !== undefined) batch.values.push(value);
      if (base !== undefined) batch.bases.push(base);
      used += size;
    }
    yield batch;
  }

  /** From here on the join holds what the run wrote up to `counters`. */
  #hold(counters: Counters): void {
    const id = this.#join;
    if (id === undefined) return;
    const { component } = this.installation;
    this.capture.ledger.hold(
      {
        heads: async (rows) => {
          const width = this.installation.kinds.get(rows[0]?.table ?? "")?.size ?? 1;
          const out = [];
          for (const batch of Heads.batches(rows, width))
            out.push(...(await this.ctx.runQuery(component.protocol.heads, { id, rows: batch })));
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
          return await Promise.all(heads.map((head, at) => this.#value(head, out[at])));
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

  /** The value a join holds under `head`: `held` itself, or its edit applied to the field's `B`. */
  async #value(head: Head, held: unknown): Promise<unknown> {
    if (head.edit !== true) return held;
    const delta = Deltas.decode(held);
    if (delta === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "A join's edit does not decode.");
    const base = await this.source.based(head.table, head.rowId, head.field);
    if (base === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "A join's edit names a field with no B.");
    return Deltas.apply(this.source.rendered(base), delta);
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
      const { embeddedJoined, value, refused }: Joined = await this.ctx.runMutation(
        Transport.reference<"mutation">(getFunctionName(reference)),
        {
          ...args,
          [Transport.FIELD]: {
            join: { id: this.#join, ...(entropy === undefined ? {} : { entropy }) },
          },
        },
      );
      this.#hold(embeddedJoined);
      if (refused !== undefined) throw hostedError("EMBEDDED_INVALID_ARGUMENT", refused);
      return value;
    } finally {
      this.capture.clearMaterialized();
    }
  }

  /**
   * Opens the run's join at its first nested call, with what its nested calls read of a device's
   * replay: its bases, and the checkpoints its run has not taken.
   */
  async #open(): Promise<string> {
    const { replayed } = this;
    const counters = this.counters;
    const replay =
      replayed === undefined
        ? undefined
        : {
            ...this.#record(),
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
