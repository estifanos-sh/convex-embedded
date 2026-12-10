import { Tagged } from "./tagged";
import type { Infer, Value, ValidatorJSON } from "convex/values";
import { internalMutationGeneric } from "convex/server";
import type {
  FunctionArgs,
  FunctionReturnType,
  GenericDataModel,
  GenericMutationCtx,
  RegisteredMutation,
} from "convex/server";

import { Meter, type Opened } from "../component/meter";
import { Hex } from "../lib/digest";
import { Reader } from "../lib/reader";
import type { Beyond } from "../component/pushed";
import { type Cut } from "../component/sequenced/cut";
import { Handed } from "../component/sequenced/handed";
import { Tail, type Tailed } from "../component/sequenced/tail";
import { wireContractId } from "../contract/wire";
import { Domain } from "../lib/domain";
import { hostedError, inadmissible } from "../lib/error";
import { Limit, type Usage } from "../lib/limit";
import { LIMITS } from "../lib/limits";
import { DocumentSize } from "../lib/size";
import { hashValue } from "../lib/hash";
import { validateJson } from "../client/validate";
import { fieldValue } from "../schema/field";
import { Writer } from "../sequence/id";
import { decodeNamed } from "../sequence/room/scope";
import { Value as Values } from "../client/value";
import {
  Envelopes,
  type Forwarded,
  type Join,
  type Joined,
  mutationTransportValidator,
  type Postponed,
  type Pushed,
  type PushedField,
  type Replayed,
  type Rerun,
  type Seat,
  type Wrote,
  transportedValidator,
} from "./batch";
import { Crossed } from "./crossed";
import { Lineage } from "../component/sequenced/lineage";
import { Stands } from "./stands";
import { Missed } from "./missed";
import { Overtaken } from "./overtaken";
import { Unjudged } from "./unjudged";
import { Folds } from "./folds";
import { Packed } from "./packed";
import { Bases } from "./bases";
import { type Capture, memberKey, type Render } from "./capture";
import type { Installation } from "./installation";
import { Principal } from "./principal";
import { Digests } from "./digests";
import { Same } from "./same";
import { digest } from "../component/chunked/version";
import { Respelled as Names } from "./respelled";
import { HeldKind } from "./held";
import { Inserts } from "./inserts";
import { Paged } from "./paged";
import { Taken } from "../component/sequenced/taken";
import { Run } from "./run";
import { Swaps } from "./swaps";
import type { Mutation } from "./mutation";
import { Settles, valueOf } from "./settles";
import { Transport } from "./transport";
import type { RoomPush } from "../component/room";
import type { Marks } from "./marks";
import { type Entry, type Hosted, type Verdict, Writes } from "./writes";
import { Schema } from "../sequence/schema";
import type {
  Adopted,
  Born,
  Deferred,
  Delta,
  Fence,
  Lowered,
  Prepared as Carried,
  Reads as Needed,
  Rendered,
  Snapshot,
} from "../../../../docs/spec/fields/log.yaml";
import type { Unnamed } from "../../../../docs/spec/fields/hosted.yaml";
import type { Respelled } from "../../../../docs/spec/fields/lineage.yaml";
import type { Patch } from "../../../../docs/spec/mutations/revisions.yaml";
import type { Assigned } from "../../../../docs/spec/fields/merge.yaml";
import type { Added, Invited } from "../../../../docs/spec/sync/keys.yaml";
import type { Audience } from "../../../../docs/spec/fields/sealed.yaml";
import type {
  Ranked,
  Scope,
  Superseded as SupersededLaw,
} from "../../../../docs/spec/sync/peers.yaml";
import type { Forward as ForwardLaw } from "../../../../docs/spec/sync/push.yaml";
import type {
  Admitted,
  Calls,
  Runs,
  Transport as ReplayTransport,
} from "../../../../docs/spec/mutations/replay.yaml";

/** The bytes of an envelope's sender handle (fields/sealed.yaml, Envelope). */
const HANDLE = 8;

/** {@link Respelled}: a run's hosted ids spelled as their devices minted them, and those minted ids. */
interface Unspelled {
  readonly spelling: Names;
  readonly minted: ReadonlySet<string>;
}

/** {@link Rendered}: a merge's row as its view's cuts render it, rendered once for its push and its store. */
interface Merged {
  readonly value: Value | undefined;
  readonly digest: string;
  readonly unmoved: boolean;
  readonly held: Value | undefined;
}

type Ctx = GenericMutationCtx<GenericDataModel>;
export type Logged = FunctionReturnType<
  Installation["component"]["fields"]["push"]
>["records"][number];
type PushArgs = FunctionArgs<Installation["component"]["fields"]["push"]>;
export type LogEntry = PushArgs["records"][number] & Pick<PushArgs, "tails">;
/** {@link Snapshot} */
export interface Logs {
  readonly logged?: Logged;
  readonly handed: ReadonlyMap<string, Handed>;
}
/**
 * A replicated mutation's transport: the internal mutation that runs the same handler for a
 * device's record or a nested call inside another replicated mutation's run
 * ({@link ReplayTransport}).
 */
export class Replays {
  constructor(
    private readonly mutation: Mutation,
    private readonly replayable: boolean,
  ) {}

  get args(): ValidatorJSON {
    return this.mutation.args;
  }

  get installation(): Installation {
    return this.mutation.installation;
  }

  registered(): RegisteredMutation<"internal", Record<string, unknown>, unknown> {
    const declared = this.mutation.declaration;
    return internalMutationGeneric({
      get args() {
        return declared.transport;
      },
      handler: async (
        ctx: Ctx,
        { [Transport.FIELD]: crossed, ...authored }: Record<string, unknown>,
      ): Promise<unknown> =>
        Crossed.encode(
          transportedValidator(),
          await this.#handle(ctx, Crossed.decode(mutationTransportValidator(), crossed), authored),
        ),
    });
  }

  async #handle(
    ctx: Ctx,
    transport: Infer<ReturnType<typeof mutationTransportValidator>>,
    authored: Record<string, unknown>,
  ): Promise<Replayed | Postponed | Joined | Forwarded> {
    const { installation, declaration: declared } = this.mutation;
    declared.sealed.ensure(authored);
    const room =
      "replay" in transport
        ? transport.replay.room === undefined || transport.replay.trial === undefined
          ? transport.replay.room
          : transport.replay.room - 1
        : "join" in transport
          ? transport.join.room
          : undefined;
    const opened: Opened = {
      count: "replay" in transport ? 1 : 0,
      state: { kind: "open" },
      ...(room === undefined ? {} : { room }),
    };
    const guarded = Transport.ctx(
      Meter.guard(ctx, installation.loads, opened, [
        installation.component.fields.push,
        installation.component.fields.rendered,
      ]),
      this.replayable ? "public" : "internal",
    );
    if ("join" in transport) return await this.joined(guarded, authored, transport.join, opened);
    const { name } = await guarded.meta.getFunctionMetadata();
    // A device calls only public functions, so its record names no internal one.
    if (!this.replayable)
      throw hostedError(
        "EMBEDDED_UNSUPPORTED",
        `Embedded mutation replication cannot invoke internal mutation ${name}.`,
      );
    if ("forward" in transport) return await this.forwarded(guarded, authored);
    const { replay } = transport;
    const stood = new Stands(replay.stood);
    const replayed = await this.replay(
      guarded,
      name,
      authored,
      {
        ...replay,
        written: new Set(replay.written.map(({ table, rowId }) => `${table}\u0000${rowId}`)),
        deferred: new Set(
          (replay.deferred ?? []).map(({ table, rowId }) => memberKey(table, rowId)),
        ),
        holds: new Set(replay.holds),
        woken: new Map(replay.woken.map(({ field, job }) => [field, job])),
        stood,
      },
      opened,
      Meter.log(
        installation.loads.of(installation.component.fields.push),
        replay.admission === undefined ? Meter.admits(replay.epoch === null) : {},
        1,
      ),
    );
    await stood.restore(guarded.db, true);
    if (replay.trial === undefined) return replayed;
    await Folds.ensure(
      guarded,
      installation,
      await Folds.left(guarded, Folds.crossed(replay.trial, [])),
    );
    return { ...replayed, contexts: replayed.contexts + 1 };
  }

  /**
   * {@link Invited}: each membership row this record inserted naming its own caller, the
   * application's join, which the record's one `fields.push` admits, in its transaction, as the
   * join that caller filed with the keyring of the audience row it names.
   */
  async #admits(
    ctx: Ctx,
    capture: Capture,
  ): Promise<Array<{ principal: string; table: string; row: string }>> {
    const { memberships } = this.mutation.installation;
    const admits: Array<{ principal: string; table: string; row: string }> = [];
    let principal: string | undefined;
    for (const { table, id, inserted } of capture.ledger.rows()) {
      const readers = memberships.get(table);
      if (!inserted || readers === undefined) continue;
      const row = await capture.known(table, id);
      const user = row?.[readers.field];
      const audience = row?.[readers.audience];
      if (typeof user !== "string" || typeof audience !== "string") continue;
      if (principal === undefined) {
        const opened = await Principal.open(ctx);
        principal = opened?.user ?? opened?.identity.tokenIdentifier;
      }
      if (principal === undefined || user !== principal) continue;
      admits.push({ principal, table: readers.table, row: audience });
    }
    return admits;
  }

  /** {@link ForwardLaw}, {@link Added} */
  async forwarded(ctx: Ctx, authored: Record<string, unknown>): Promise<Forwarded> {
    const { result, capture } = await this.mutation.run(ctx, authored);
    if (capture.touches(this.mutation.installation.memberships))
      throw hostedError(
        "EMBEDDED_UNHELD",
        "a device's call that inserts, deletes or moves a membership runs on the device once it holds what it reads",
      );
    const value = result === undefined ? null : result;
    const refused = this.mutation.refusal(value, capture);
    if (refused !== undefined) throw hostedError("EMBEDDED_INVALID_ARGUMENT", refused);
    return { value };
  }

  async joined(
    ctx: Ctx,
    authored: Record<string, unknown>,
    join: Join,
    opened: Opened,
  ): Promise<Joined> {
    const run = new Run(ctx, this.mutation.installation, undefined, join, opened);
    const handled = await run.handle(this.mutation.handler, authored);
    const value = handled === undefined ? null : handled;
    // Convex checks a nested call's return value after its subtransaction commits, so a value its
    // validator refuses keeps the call's writes: the rows keep them, and the refusal goes back.
    const refused = this.mutation.refusal(value, run.capture);
    const answered = await run.answer();
    const joined = {
      ...answered,
      value,
      unmetered: run.unmetered,
      ...(refused === undefined ? {} : { refused }),
    };
    const size = DocumentSize.value([joined]);
    if (size > LIMITS.functionResultBytes) {
      const { name } = await ctx.meta.getFunctionMetadata();
      throw inadmissible("limitExceeded", Limit.result(name, size));
    }
    return joined;
  }

  /**
   * The arguments a record's handler runs with: `authored` itself, or a copy with each declared
   * whole value a held field's head or a field row applied at the head its run reads rewrote
   * ({@link Needed}, {@link Lowered}), which the replay validates as Convex validates a call's own.
   */
  handed(
    authored: Record<string, unknown>,
    heads: readonly { argument?: string; expected?: unknown }[] | undefined,
    fields: readonly { argument: string; value: Value }[],
  ): Record<string, unknown> {
    let handed = authored;
    const rewrite = (argument: string, expected: unknown) => {
      if (handed === authored) handed = { ...authored };
      handed[argument] = expected;
    };
    for (const head of heads ?? []) {
      if (head.argument === undefined) continue;
      if (!Object.hasOwn(handed, head.argument))
        throw hostedError("EMBEDDED_INVARIANT", `a held field's argument ${head.argument} unsent`);
      rewrite(head.argument, head.expected);
    }
    for (const { argument, value } of fields) {
      if (!Object.hasOwn(handed, argument))
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", `a field row's argument ${argument} unsent`);
      rewrite(argument, value);
    }
    return handed;
  }

  /** {@link Needed}: each field row's declared argument as its row renders applied at the head. */
  static async #authored(
    this: void,
    source: Bases | undefined,
    fields: readonly PushedField[],
  ): Promise<{ argument: string; value: Value }[]> {
    const out: { argument: string; value: Value }[] = [];
    if (source === undefined) return out;
    for (const pushed of fields) {
      if (pushed.argument === undefined) continue;
      const value = await source.authored(pushed);
      if (value !== undefined) out.push({ argument: pushed.argument, value });
    }
    return out;
  }

  /** {@link Carried}: the held field's value as the record's row holds it, `render(S)` as the
   * push's check read it on this transaction's snapshot. */
  async #stored(
    ctx: Ctx,
    capture: Capture,
    { table, rowId, name }: { table: string; rowId: string; name: string },
  ): Promise<Value> {
    const kind = this.mutation.installation.kinds.get(table)?.get(name);
    if (kind === undefined) throw hostedError("EMBEDDED_INVARIANT", `${table}.${name} is held`);
    const id = ctx.db.normalizeId(table, rowId);
    return valueOf(id === null ? null : await capture.row(table, id), name, kind);
  }

  /** {@link Admitted}, {@link Deferred}, {@link Rendered}, {@link Fence}, {@link Born},
   * {@link Unnamed} */
  async replay(
    ctx: Ctx,
    functionName: string,
    authored: Record<string, unknown>,
    replay: Rerun,
    opened: Opened,
    logging: Partial<Usage>,
    log?: (record?: LogEntry) => Promise<Logs>,
    marks?: Marks,
    lefts?: Map<string, Value>,
    taken: ReadonlyMap<string, string> = new Map(),
  ): Promise<Replayed | Postponed> {
    const { component } = this.mutation.installation;
    const { pushed } = replay;
    const contractId = wireContractId(replay.contractId);
    const writer = Writer.replica(replay.replicaId).bytes.slice().buffer;
    const { identity } = replay;
    const carried =
      pushed.files.length === 0
        ? []
        : await ctx.runQuery(component.protocol.carried, {
            ...(identity === undefined ? {} : { identity }),
            replicaId: replay.replicaId,
            storageIds: pushed.files.map(({ storageId }) => storageId),
          });
    const files = pushed.files.map(({ ordinal, frame }, at) => ({
      ordinal,
      frame,
      file: carried[at] ?? null,
    }));
    const run = new Run(
      ctx,
      this.mutation.installation,
      {
        replay,
        files,
        logging,
        source: (capture) =>
          new Bases(
            ctx,
            this.mutation.installation,
            Bases.named(replay.pushed.fields),
            (replay.pushed.held ?? []).map(({ table, rowId }) => ({ table, rowId })),
            replay.written,
            async (table: string, field: string, value: Value) =>
              await capture().lineages.hosted(table, field, value),
            (table: string, field: string, value: Value) =>
              capture().lineages.placed(table, field, value),
            (pairs) => capture().lineages.hand(pairs, []),
            async (table: string, rowId: string) => await capture().base(table, rowId),
            replay.tails,
            Inserts.minted(replay.pushed.inserts),
            replay.run,
            log === undefined ? undefined : async () => (await log()).handed,
          ),
      },
      undefined,
      opened,
    );
    for (const head of replay.heads ?? [])
      run.capture.head(
        head.table,
        head.rowId,
        head.name,
        head.left === true
          ? Replays.#left(lefts, head)
          : head.read === undefined
            ? await this.#stored(ctx, run.capture, head)
            : head.read,
        head.born === true,
      );
    run.capture.stand(
      replay.stood,
      new Set(
        [...(replay.heads ?? []), ...pushed.fields].map(({ table, rowId }) =>
          memberKey(table, rowId),
        ),
      ),
    );
    if (replay.need !== undefined) {
      const need = Packed.decode(replay.need.rows);
      if (need === undefined) throw hostedError("EMBEDDED_INVARIANT", "a replay's rows unpacked");
      run.capture.need(
        new Set(replay.need.tables),
        new Set(need.map(({ table, rowId }) => memberKey(table, rowId))),
      );
    }
    const handed = this.handed(
      authored,
      replay.heads,
      await Replays.#authored(run.source, pushed.fields),
    );
    if (handed !== authored) validateJson(handed, this.mutation.args, "args", run.capture);
    await Tagged.run(pushed.randomSeed, async () => {
      const began = marks?.now() ?? 0;
      try {
        await run.handle(this.mutation.handler, handed);
      } catch (error) {
        Replays.#unmissed(run.capture, opened);
        throw error;
      }
      Replays.#unmissed(run.capture, opened);
      marks?.add("handler", began);
      const settling = marks?.now() ?? 0;
      await run.settle();
      marks?.add("settle", settling);
    });
    await new Swaps(run.capture).apply(pushed.swaps ?? []);
    run.schedules.finish();
    run.uploads.finish();
    const capture = run.capture;
    const admits = await this.#admits(ctx, capture);
    const inserts = Inserts.match(Inserts.decode(pushed.inserts), capture.ledger.inserts());
    // The rows the device's inserts took, by hosted id, go by `effects.inserts` alone (Inserts.taken).
    const took = new Set<string>();
    const minted = new Map<string, string>();
    const placed = new Map<string, number>();
    for (const { ordinal, id, localId } of inserts.taken) {
      took.add(id);
      if (localId === undefined) continue;
      minted.set(id, localId);
      placed.set(id, ordinal);
    }
    capture.lineages.took(inserts.taken);
    let hosted: ReadonlyMap<string, string> | undefined;
    const author = new Writes(capture, this.mutation.installation);
    const names = (table: string, rowId: string): string => {
      hosted ??= new Map(
        inserts.taken.flatMap(({ table: owner, id, localId }) =>
          localId === undefined ? [] : [[`${owner}\u0000${localId}`, id] as const],
        ),
      );
      return hosted.get(`${table}\u0000${rowId}`) ?? rowId;
    };
    const verdicts = await author.verdicts(pushed.fields, names);
    const holding = new Set(
      (replay.heads ?? []).map(({ table, rowId, name }) => Lineage.ref(table, rowId, name)),
    );
    const entries = await author.entries();
    const unheld: typeof entries = [];
    const kept: typeof entries = [];
    for (const entry of entries) {
      const { table, rowId, field, ref, kind, value, inserted } = entry;
      if (HeldKind.decode(kind) === undefined || holding.has(ref)) continue;
      const stood = capture.stood(table, rowId)?.get(field);
      if (stood !== undefined && Values.equal(value, stood)) {
        kept.push(entry);
        continue;
      }
      const found = inserted ? null : await capture.base(table, rowId);
      (found !== null && Values.equal(value, fieldValue(found, field)) ? kept : unheld).push(entry);
    }
    if (kept.length > 0) {
      const lagging = await ctx.runQuery(component.chunks.unfolded, {
        fields: kept.map(({ ref }) => ref),
      });
      unheld.push(...kept.filter((_, at) => lagging[at] === true));
    }
    const holds = replay.holds;
    if (holds !== undefined && unheld.some(({ ref }) => holds.has(ref))) throw Overtaken.encode(0);
    const starts = entries.filter(
      ({ inserted, kind, value }) =>
        inserted &&
        kind !== undefined &&
        HeldKind.decode(kind) === undefined &&
        Schema.unnamed(kind, value),
    );
    const joined = run.joined;
    await run.close();
    const beyond = Replays.#beyond(capture, run);
    const rendering =
      this.#rendering(capture, verdicts, replay.heads ?? [], run, joined, beyond) ||
      unheld.length > 0 ||
      starts.length > 0;
    const tried = new Set((replay.tried ?? []).map(({ table, rowId }) => memberKey(table, rowId)));
    const deferring = replay.deferred ?? new Set<string>();
    const wrote =
      tried.size === 0 && deferring.size === 0
        ? []
        : [...capture.ledger.rows()].flatMap(({ table, id, plain }) => {
            const row = memberKey(table, id);
            return tried.has(row) || (plain && deferring.has(row)) ? [{ table, rowId: id }] : [];
          });
    if (
      wrote.length > 0 ||
      (rendering && replay.judged !== true && (replay.heads?.length ?? 0) > 0)
    )
      throw Unjudged.encode(0, wrote);
    const named = run.source?.rows ?? [];
    if (rendering) await capture.again(named);
    const started = await this.#started(verdicts, run);
    const written = verdicts.flatMap((verdict) => (verdict.verdict === "refused" ? [] : [verdict]));
    const outcome = written.some(({ verdict }) => verdict === "head")
      ? "head"
      : written.length > 0 || (replay.heads?.length ?? 0) > 0
        ? "merge"
        : "none";
    const merged = new Map<string, Merged>();
    const prepared = replay.run;
    const viewed = await this.#viewed(rendering, verdicts, run);
    const fresh = new Map<string, string>();
    const rows = new Map<string, string>();
    for (const { table, rowId, ref } of [...verdicts, ...(run.source?.adopted ?? [])]) {
      if (replay.woken.has(ref) || fresh.has(ref)) continue;
      const row = `${table}\u0000${rowId}`;
      const job =
        rows.get(row) ??
        [...(this.installation.kinds.get(table)?.keys() ?? [])]
          .map((name) => replay.woken.get(Lineage.ref(table, rowId, name)))
          .find((woke) => woke !== undefined) ??
        (await new Settles(ctx.scheduler).logged(table, rowId));
      rows.set(row, job);
      fresh.set(ref, job);
    }
    const woken = (ref: string): string | undefined => replay.woken.get(ref) ?? fresh.get(ref);
    const args: LogEntry = {
      writer,
      ...(identity === undefined ? {} : { identity }),
      root: replay.replicaRoot,
      envelope: Envelopes.of(replay.replicaId, contractId, {
        ...pushed,
        args: await capture.lineages.bind(authored),
        functionName,
      } satisfies Pushed),
      clock: pushed.clock,
      minted: pushed.minted,
      ...(pushed.chain === undefined ? {} : { chain: pushed.chain }),
      ...Envelopes.stamped(pushed.held ?? []),
      ...(replay.low === undefined ? {} : { low: replay.low }),
      ...(replay.from === undefined ? {} : { from: replay.from }),
      rows: pushed.fields.map(({ row }) => row),
      acked: replay.acked,
      epoch: replay.epoch,
      outcome,
      effects: {
        inserts: Taken.encode(inserts.taken),
        schedules: run.schedules.list().map((id, ordinal) => ({ ordinal, id })),
        uploads: run.uploads.list().map((url, ordinal) => ({ ordinal, url })),
        revisions: run.revisions.named(),
      },
      filed: [...new Set(inserts.taken.map(({ table }) => table))].filter((table) =>
        this.installation.named.has(table),
      ),
      ...(admits.length === 0 ? {} : { admits }),
      ...Replays.#room(this.installation, capture, pushed, verdicts, {
        plain:
          inserts.taken.length === 0 &&
          run.schedules.list().length === 0 &&
          run.uploads.list().length === 0 &&
          pushed.files.length === 0 &&
          (pushed.held ?? []).length === 0 &&
          verdicts.length === 0 &&
          ![...capture.ledger.rows()].some(({ deleted }) => deleted),
      }),
      seq: replay.seq,
      fields: await Promise.all(
        verdicts.map(async (verdict) => {
          const cuts = viewed.get(verdict);
          return Replays.#field(
            verdict,
            started.has(verdict.ref),
            verdict.verdict === "head" ? await author.hosting(verdict) : undefined,
            cuts,
            rendering ? await this.#held(capture, run.source, verdict, cuts, merged) : undefined,
            woken(verdict.ref),
          );
        }),
      ),
      rendering,
      ...(beyond === undefined ? {} : { beyond }),
      fence: Paged.encode(
        rendering ? [] : named.filter(({ table, rowId }) => capture.handed(table, rowId)),
      ),
      bump: Paged.encode(capture.fenced()),
      tails: Replays.#handed(run.source?.tails(names) ?? [], verdicts, replay.replicaId),
      adopted: (run.source?.adopted ?? []).map(({ table, rowId, field, ref, kind, step }) => ({
        field: ref,
        owner: { table, rowId, name: field },
        kind,
        step,
      })),
      ...(starts.length === 0
        ? {}
        : {
            starts: await Promise.all(
              starts.map(async (entry) => {
                const { field, owner, kind, written, ids, digest } = await author.hosting(entry);
                return {
                  field,
                  owner,
                  kind,
                  digest,
                  ...(written === undefined ? {} : { written }),
                  ...(ids === undefined ? {} : { ids }),
                };
              }),
            ),
          }),
    };
    const deferred = {
      push: args,
      woken: [...fresh].map(([field, job]) => ({ field, job })),
      kinds: verdicts.map(({ ref, kind }) => ({ field: ref, kind })),
      fresh: [...(run.source?.fresh(names) ?? [])].map(([field, tail]) => ({
        field,
        tail: tail.wire,
      })),
    };
    const heads: Wrote[] = [];
    let unspelled: Unspelled | undefined;
    const unspelling = (): Unspelled =>
      (unspelled ??= Replays.#unspelled(
        new Map([...taken, ...minted]),
        capture.lineages.learned(replay.named, took),
      ));
    for (const head of replay.heads ?? []) {
      const { table, rowId, name, digest: expected, unminted, spelled, moved, emptied } = head;
      const place = { table, rowId, name };
      const held = (await capture.ledger.left(table, rowId, name))?.value;
      const left = held === null && emptied !== true ? this.#empty(table, name) : held;
      const authored =
        emptied === true &&
        (left === null || (left !== undefined && Values.equal(left, this.#empty(table, name))));
      const wrote: Wrote =
        left === null || authored
          ? place
          : left === undefined
            ? {
                ...place,
                unwritten: true as const,
                ...(capture.lifted(table, rowId, name) ? { seated: true as const } : {}),
                ...(moved === true ? { kept: true as const } : {}),
              }
            : Replays.#wrote(
                place,
                left,
                capture.digest(table, rowId, name, left),
                { expected, unminted, spelled },
                unspelling,
                () => capture.restored(table, rowId, name),
              );
      heads.push(wrote);
      const ref = Lineage.ref(table, rowId, name);
      const exact = left !== undefined && left !== null && Replays.#exact(wrote);
      const value =
        wrote.respelled !== undefined && left !== undefined && left !== null
          ? left
          : (head.expected ?? (exact ? left : undefined));
      if (value === undefined) lefts?.delete(ref);
      else lefts?.set(ref, value);
    }
    let seats: ReadonlyMap<string, Seat> = new Map();
    const left = async () => {
      const digests = new Digests(pushed.rows, minted, pushed.randomSeed, placed);
      const rows = await capture.changes(digests);
      const same = Same.encode(digests.places);
      return {
        ...(replay.heads === undefined
          ? {}
          : {
              heads: heads.map((head) => {
                const seat = seats.get(`${memberKey(head.table, head.rowId)}\u0000${head.name}`);
                return seat === undefined ? head : { ...head, seat };
              }),
            }),
        rows,
        ...(same.length === 0 ? {} : { same }),
        written: [...capture.ledger.rows()].flatMap(({ table, id, plain }) =>
          (rendering || plain) && !took.has(id) ? [{ table, rowId: id }] : [],
        ),
        named: capture.lineages.learned(replay.named, took),
        numbers: capture.lineages.numbers,
        unmetered: run.unmetered,
        contexts: opened.count,
        ...(unheld.length === 0
          ? {}
          : {
              hosted: unheld.map(({ ref }) => ({ field: ref })),
            }),
      };
    };
    await run.owe(false, rendering && (written.length > 0 || starts.length > 0));
    const folds = written.length === 0 && starts.length === 0 && unheld.length === 0;
    if (prepared?.defers === true && (!rendering || folds)) {
      if (rendering) seats = await this.#folds(ctx, capture, replay);
      return { deferred, ...(await left()) };
    }
    const logged =
      log === undefined
        ? (
            await ctx.runMutation(component.fields.push, {
              ...Replays.pushing([args]),
              ...(replay.admission === undefined ? {} : { admission: replay.admission }),
            })
          ).records[0]
        : (await log(args)).logged;
    if (logged === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "a field push answered no record");
    const digests = new Map<string, string>();
    if (rendering) {
      const writes = await this.#store(capture, verdicts, logged.rendered, digests, merged);
      writes.push(...(await this.#begun(capture, starts, logged.rendered)));
      seats = await this.#folds(ctx, capture, replay, unheld);
      if (writes.length > 0) await ctx.runMutation(component.fields.rendered, { writes });
    }
    await run.owe(true);
    return Replays.logged({ deferred, ...(await left()) }, logged, digests);
  }

  /** {@link Deferred} */
  async #folds(
    ctx: Ctx,
    capture: Capture,
    replay: {
      readonly pushed: { readonly counter: number };
      readonly heads?: Parameters<Capture["leave"]>[0];
    },
    unheld: readonly Entry[] = [],
  ): Promise<ReadonlyMap<string, Seat>> {
    await capture.render(
      await this.mutation.hold(ctx, capture, unheld, undefined, replay.pushed.counter + 1),
    );
    capture.leave(replay.heads ?? []);
    await capture.unseat();
    return capture.seats;
  }

  /**
   * {@link Ranked}, {@link SupersededLaw}, {@link Audience}: what a record's push carries for its
   * rooms: its frames and claims, each scope's row it wrote ({@link Scope}) with the plain fields named
   * (none where it wrote only collaborative fields of it) and the room its audience field leaves it
   * in, so every unit its push renders takes its marks and its cells' sources, a synthesized one
   * where no frame made it; the cells its run read; whether every write it made is a plain field
   * of an existing row; and each sealed write's audience row as the run left it beside its
   * envelope's sender handle. None for a record that writes no room row.
   */
  static #room(
    this: void,
    installation: Installation,
    capture: Capture,
    pushed: Pick<Pushed, "frames" | "claims">,
    verdicts: readonly Pick<Entry, "table" | "rowId">[],
    { plain }: { plain: boolean },
  ): { room?: RoomPush } {
    const { frames, claims } = pushed;
    const accounted = (frames ?? []).some(({ room }) => decodeNamed(room).kind === "account");
    const written = new Map(capture.cells);
    for (const { table, rowId } of verdicts)
      if (!written.has(`${table}\u0000${rowId}`)) written.set(`${table}\u0000${rowId}`, new Set());
    const units = [];
    const sealed = [];
    for (const [key, cells] of written) {
      const [table = "", rowId = ""] = key.split("\u0000");
      if (!installation.roomed(table) && !accounted) continue;
      const left = capture.left(table, rowId);
      const room = installation.room(table, rowId, left);
      units.push({
        table,
        rowId,
        unit: "",
        ...(typeof room === "string" ? { room } : {}),
        cells: [...cells],
      });
      for (const declared of installation.sealed.get(table) ?? []) {
        const value = left?.[declared.field];
        const row = left?.[declared.audience];
        if (
          !cells.has(declared.field) ||
          !(value instanceof ArrayBuffer) ||
          typeof row !== "string"
        )
          continue;
        const handle = Replays.#sender(value);
        if (handle !== undefined) sealed.push({ table: declared.table, row, handle });
      }
    }
    if (frames === undefined && claims === undefined && units.length === 0) return {};
    return {
      room: {
        ...(frames === undefined ? {} : { frames }),
        ...(claims === undefined ? {} : { claims }),
        ...(frames === undefined && claims === undefined ? {} : { read: [...capture.fields] }),
        ...(units.length === 0 ? {} : { units }),
        ...(sealed.length === 0 ? {} : { sealed }),
        ...(plain ? { plain: true as const } : {}),
      },
    };
  }

  /** {@link Audience}: an envelope's sender handle, the 8 bytes after its version and generation,
   * each a varint (fields/sealed.yaml, Envelope); none for a value too short to be one. */
  static #sender(this: void, envelope: ArrayBuffer): string | undefined {
    const input = new Reader(new Uint8Array(envelope));
    try {
      input.u32();
      input.u32();
      return Hex.encode(input.take(HANDLE));
    } catch {
      // A value too short to spell a header and a handle names no sender.
      return undefined;
    }
  }

  /** {@link Needed}: a handler that read a row outside those it was handed ends its replay, with
   * every such row, whatever it did with the reads, for they read as the row holds it. */
  static #unmissed(this: void, capture: Capture, opened: Opened): void {
    const rows = capture.missed;
    if (rows.length > 0) throw Missed.encode(rows, opened.count);
  }

  /** {@link Delta}: one `fields.push` of `records`, handed each field's tail once. */
  static pushing<Record extends Pick<PushArgs, "tails">>(
    this: void,
    records: readonly Record[],
  ): { records: Omit<Record, "tails">[]; tails: PushArgs["tails"] } {
    const tails = new Map<string, Handed>();
    for (const { tails: held } of records)
      for (const { field, tail } of held)
        tails.set(field, (tails.get(field) ?? new Handed()).merge(tail));
    return {
      records: records.map(({ tails: _tails, ...record }) => record),
      tails: [...tails].map(([field, tail]) => ({ field, tail: tail.wire })),
    };
  }

  /** {@link Runs} */
  static logged(
    this: void,
    { deferred, ...left }: Postponed,
    { rendered: _, tails, born, ...answered }: Logged,
    digests: ReadonlyMap<string, string> = new Map(),
  ): Replayed {
    const births = new Set(Paged.decode(born));
    const viewed = new Map(deferred.fresh.map(({ field, tail }) => [field, new Handed(tail)]));
    return {
      ...answered,
      ...left,
      tails: Replays.#fresh(viewed, tails).map(({ field, tail }) => {
        const digest = digests.get(field);
        return { field, tail: digest === undefined ? tail : { ...tail, digest } };
      }),
      woken: deferred.woken,
      born: deferred.kinds.flatMap(({ field, kind }) =>
        births.has(field) ? [{ field, kind }] : [],
      ),
    };
  }

  /** {@link Delta}: a field's whole tail where the record compiles it, else what its write reads. */
  static #handed(
    this: void,
    tails: readonly { field: string; tail: Tailed }[],
    verdicts: readonly Verdict[],
    replicaId: string,
  ): { field: string; tail: Tailed }[] {
    const compiled = new Set(
      verdicts.flatMap(({ ref, verdict }) => (verdict === "head" ? [ref] : [])),
    );
    const writer = Writer.replica(replicaId).hex;
    return tails.map(({ field, tail }) => ({
      field,
      tail: compiled.has(field) ? tail : Tail.slim(tail, writer),
    }));
  }

  /** {@link Delta}: what this record added to the tails its push handed it. */
  static #fresh(
    this: void,
    viewed: ReadonlyMap<string, Handed> | undefined,
    pushed: readonly { field: string; tail: Tailed }[],
  ): { field: string; tail: Tailed }[] {
    const out = new Map(viewed);
    for (const { field, tail } of pushed)
      out.set(field, (out.get(field) ?? new Handed()).merge(tail));
    return [...out].map(([field, tail]) => ({ field, tail: tail.wire }));
  }

  /** {@link Rendered}: the cuts of each merge a rendering push renders, in one view ({@link Room}). */
  async #viewed(
    rendering: boolean,
    verdicts: readonly Verdict[],
    run: Run,
  ): Promise<ReadonlyMap<Verdict, Cut[]>> {
    const source = run.source;
    if (!rendering || source === undefined) return new Map();
    const merges = verdicts.filter(({ verdict, at }) => verdict === "merge" && at !== undefined);
    const cuts = await source.rendered(merges);
    return new Map(merges.map((verdict, at) => [verdict, cuts[at] ?? []]));
  }

  /** {@link Deferred}: what the record did beyond its collaborative fields that its push's effects
   * do not carry, which the component's check of a deferred record reads; none where it did none. */
  static #beyond(this: void, capture: Capture, run: Run): Beyond | undefined {
    let plain = 0;
    let deleted = 0;
    for (const touched of capture.ledger.rows()) {
      if (touched.deleted) deleted += 1;
      else if (touched.plain && touched.changed && !touched.inserted) plain += 1;
    }
    const beyond = { plain, deleted, files: run.files.count, removed: run.removed };
    return plain + deleted + beyond.files + beyond.removed === 0 ? undefined : beyond;
  }

  /** {@link Deferred}: a record defers where it writes at head nowhere, names no revision and
   * joins no nested call, and names no collaborative row, or one row's whose collaborative fields
   * are its whole effect and which its transaction does not hold. */
  #rendering(
    capture: Capture,
    verdicts: readonly Verdict[],
    heads: readonly { table: string; rowId: string }[],
    run: Run,
    joined: boolean,
    beyond: Beyond | undefined,
  ): boolean {
    if (joined || run.revisions.named().length > 0) return true;
    const rows = new Set<string>();
    for (const { verdict, table, rowId } of verdicts) {
      if (verdict === "head" || capture.transacted(table, rowId)) return true;
      rows.add(memberKey(table, rowId));
    }
    for (const { table, rowId } of heads) rows.add(memberKey(table, rowId));
    if (rows.size === 0) return false;
    if (rows.size > 1 || beyond !== undefined || run.schedules.count > 0 || run.uploads.count > 0)
      return true;
    for (const { inserted } of capture.ledger.rows()) if (inserted) return true;
    return false;
  }

  async #started(verdicts: readonly Verdict[], run: Run): Promise<Set<string>> {
    const out = new Set<string>();
    const source = run.source;
    if (source === undefined) return out;
    for (const { table, rowId, field, ref, verdict } of verdicts) {
      if (verdict === "refused" || !source.names(table, rowId)) continue;
      const row = await run.capture.base(table, rowId);
      if (row !== null && (await source.based(table, rowId, field, row)).started) out.add(ref);
    }
    return out;
  }

  /** {@link Rendered}, {@link Calls} */
  async #held(
    capture: Capture,
    source: Bases | undefined,
    verdict: Verdict,
    cuts: readonly Cut[] | undefined,
    merged: Map<string, Merged>,
  ): Promise<{ value?: Value } | { digest: string; unmoved: boolean } | undefined> {
    if (verdict.verdict === "refused") return undefined;
    const row = await capture.base(verdict.table, verdict.rowId);
    if (row === null) return undefined;
    const value = fieldValue(row, verdict.field);
    const [moved = []] = await capture.lineages.ids(verdict.table, verdict.field, [value]);
    if (moved.length > 0) return undefined;
    if (cuts === undefined) return value === undefined ? {} : { value };
    const rendered = await this.mutation.rendered(capture, row, verdict.table, verdict.field, cuts);
    const digest = hashValue(Domain.PLAIN, rendered ?? null);
    const unmoved =
      digest === (source?.digest(verdict.ref, value) ?? hashValue(Domain.PLAIN, value ?? null));
    merged.set(verdict.ref, { value: rendered, digest, unmoved, held: value });
    return { digest, unmoved };
  }

  /** {@link Runs}: what the run's record before a head's on its field left, which it reads. */
  static #left(
    this: void,
    lefts: ReadonlyMap<string, Value> | undefined,
    head: { table: string; rowId: string; name: string },
  ): Value {
    const left = lefts?.get(Lineage.ref(head.table, head.rowId, head.name));
    if (left === undefined)
      throw hostedError(
        "EMBEDDED_INVARIANT",
        "a head handed what its run left, which it left none",
      );
    return left;
  }

  /** A record left its field as its `expected` digest names, no other value. */
  static #exact(this: void, wrote: Wrote): boolean {
    return (
      wrote.written === undefined &&
      wrote.respelled === undefined &&
      wrote.unminted === undefined &&
      wrote.unwritten === undefined
    );
  }

  /** {@link Removed}: the kind's empty value, which a handler's removal of a held field writes
   * over what it read, where the record it replays wrote another value. */
  #empty(table: string, name: string): Value {
    const kind = HeldKind.decode(this.mutation.installation.kinds.get(table)?.get(name));
    const empty = kind === undefined ? undefined : Schema.empty(kind);
    if (empty === undefined) throw hostedError("EMBEDDED_INVARIANT", `${table}.${name} is held`);
    return empty;
  }

  /** {@link Carried}: what the handler left of a held field it wrote, judged by `render(S + ops)`'s
   * digest and by its unminted form's, the items the record added written new; and
   * ({@link Respelled}) by its spelled form's, the ids the run took or found spelled as their
   * devices minted them, where the run left none of those minted spellings. A value a restore
   * wrote back stands for the record's ops ({@link Patch}). */
  static #wrote(
    this: void,
    place: { table: string; rowId: string; name: string },
    left: Value,
    at: string,
    { expected, unminted, spelled }: { expected: string; unminted?: string; spelled?: string },
    unspelling: () => Unspelled,
    restored: () => boolean,
  ): Wrote {
    if (at === expected) return place;
    if (at === unminted) return { ...place, unminted: true };
    const { spelling, minted } = unspelling();
    const minting = spelling.written(left);
    const found = minting === left ? at : digest(minting);
    if (found === (spelled ?? expected) && !Replays.#names(left, minted))
      return { ...place, respelled: at };
    return restored() ? { ...place, written: left, restored: true } : { ...place, written: left };
  }

  /** {@link Respelled}: the run's pairs, each hosted id spelled as its device minted it. */
  static #unspelled(
    this: void,
    took: ReadonlyMap<string, string>,
    learned: readonly { id: string; lineage: string }[],
  ): Unspelled {
    const spelled = new Map(took);
    for (const { id, lineage } of learned) if (lineage !== id) spelled.set(id, lineage);
    return {
      spelling: new Names((id) => spelled.get(id)),
      minted: new Set(spelled.values()),
    };
  }

  /** Whether `value` holds one of `ids`, as a string or a key. */
  static #names(this: void, value: unknown, ids: ReadonlySet<string>): boolean {
    if (ids.size === 0) return false;
    if (typeof value === "string") return ids.has(value);
    if (Array.isArray(value)) return value.some((item) => Replays.#names(item, ids));
    if (typeof value !== "object" || value === null || value instanceof ArrayBuffer) return false;
    return Object.entries(value).some(([key, item]) => ids.has(key) || Replays.#names(item, ids));
  }

  static #field(
    this: void,
    verdict: Verdict,
    started: boolean,
    hosting: Hosted | undefined,
    rendered: Cut[] | undefined,
    held: { value?: Value } | { digest: string; unmoved: boolean } | undefined,
    wake: string | undefined,
  ) {
    const { ref, kind, table, rowId, field } = verdict;
    const base = {
      field: ref,
      owner: { table, rowId, name: field },
      kind,
      started,
      ...(wake === undefined ? {} : { wake }),
      ...(held === undefined ? {} : { held }),
      ...(verdict.cap === undefined ? {} : { cap: verdict.cap }),
      ...(verdict.upTo === undefined ? {} : { upTo: verdict.upTo }),
      ...(rendered === undefined ? {} : { rendered }),
    };
    switch (verdict.verdict) {
      case "refused":
        return { ...base, at: verdict.at, refused: true as const };
      case "merge":
        return { ...base, ...(verdict.at === undefined ? {} : { at: verdict.at }) };
      case "head":
        return {
          ...base,
          ...(verdict.at === undefined ? {} : { at: verdict.at }),
          compile: {
            ...(hosting?.head === undefined
              ? {}
              : { head: hosting.head, digest: hosting.headDigest }),
            ...(hosting?.heads === undefined ? {} : { heads: hosting.heads }),
            ...(hosting?.written === undefined ? {} : { written: hosting.written }),
            ...(hosting?.ids === undefined ? {} : { ids: hosting.ids }),
          },
        };
    }
  }

  /** {@link Assigned}: each row `starts` inserted, its field the first state its start renders. */
  async #begun(
    capture: Capture,
    starts: readonly Entry[],
    rendered: readonly { field: string; cuts: Cut[]; log: string; digest?: string }[],
  ): Promise<{ log: string; digest: string; raises: boolean }[]> {
    const held = new Map(rendered.map((entry) => [entry.field, entry]));
    const writes: { log: string; digest: string; raises: boolean }[] = [];
    const renders: Render[] = [];
    for (const { table, rowId, field, ref } of starts) {
      const entry = held.get(ref);
      if (entry === undefined) continue;
      const value = await this.mutation.rendered(capture, {}, table, field, entry.cuts);
      renders.push({ table, rowId, field, value });
      const digest = hashValue(Domain.PLAIN, value ?? null);
      if (entry.digest !== digest) writes.push({ log: entry.log, digest, raises: false });
    }
    await capture.render(renders);
    return writes;
  }

  /** {@link Rendered}, {@link Adopted} */
  async #store(
    capture: Capture,
    verdicts: readonly Verdict[],
    rendered: readonly {
      field: string;
      cuts: Cut[];
      log: string;
      passed: boolean;
      digest?: string;
    }[],
    digests: Map<string, string>,
    merged: ReadonlyMap<string, Merged>,
  ): Promise<{ log: string; digest: string; raises: boolean }[]> {
    const held = new Map(rendered.map((entry) => [entry.field, entry]));
    const writes: { log: string; digest: string; raises: boolean }[] = [];
    const renders: Render[] = [];
    for (const verdict of verdicts) {
      if (verdict.verdict === "refused") continue;
      const { table, rowId, field, ref } = verdict;
      const row = await capture.base(table, rowId);
      if (row === null) continue;
      const entry = held.get(ref);
      const kept = merged.get(ref);
      const value =
        kept === undefined
          ? await this.mutation.rendered(capture, row, table, field, entry?.cuts ?? [])
          : kept.value;
      const digest = kept?.digest ?? hashValue(Domain.PLAIN, value ?? null);
      digests.set(ref, digest);
      const before = kept === undefined ? fieldValue(row, field) : kept.held;
      const moved =
        kept === undefined ? digest !== hashValue(Domain.PLAIN, before ?? null) : !kept.unmoved;
      renders.push({ table, rowId, field, value, compared: { held: before, unmoved: !moved } });
      if (entry !== undefined && entry.digest !== digest)
        writes.push({ log: entry.log, digest, raises: !moved && entry.passed });
    }
    await capture.render(renders);
    return writes;
  }
}
