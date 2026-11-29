import { Tagged } from "./tagged";
import { asObjectValidator } from "convex/values";
import type {
  GenericValidator,
  Infer,
  PropertyValidators,
  ValidatorJSON,
  Value,
} from "convex/values";
import { internalMutationGeneric } from "convex/server";
import type {
  FunctionArgs,
  FunctionReturnType,
  FunctionVisibility,
  GenericDocument,
  GenericDataModel,
  GenericMutationCtx,
  MutationBuilder,
  RegisteredMutation,
} from "convex/server";

import { Meter, type Opened } from "../component/meter";
import { Cuts, type Cut } from "../component/sequenced/cut";
import { Handed } from "../component/sequenced/handed";
import { Tail, type Tailed } from "../component/sequenced/tail";
import { wireContractId } from "../contract/wire";
import { Domain } from "../lib/domain";
import { EmbeddedDefinitionError, errorMessage, hostedError, inadmissible } from "../lib/error";
import { Limit } from "../lib/limit";
import { LIMITS } from "../lib/limits";
import { DocumentSize } from "../lib/size";
import { hashValue } from "../lib/hash";
import { type HostedIds, validateJson } from "../client/validate";
import { fieldValue } from "../schema/field";
import { Writer } from "../sequence/id";
import {
  Envelopes,
  type Forwarded,
  type Join,
  type Joined,
  type mutationTransportValidator,
  type Pending,
  type Pushed,
  type PushedField,
  type Replayed,
  type Replaying,
} from "./batch";
import type { Bases } from "./bases";
import type { Capture, Render } from "./capture";
import type { Installation } from "./installation";
import { Digests } from "./digests";
import { Inserts } from "./inserts";
import type { MutationCtx } from "./replicated";
import { Run } from "./run";
import { Declared } from "./declared";
import { Schema } from "../sequence/schema";
import type { Wake } from "./folds";
import { entryOf, Settles, valueOf } from "./settles";
import { HeldKind } from "./held";
import { digest } from "../component/chunked/version";
import { Transport } from "./transport";
import type { Marks } from "./marks";
import { type Hosting, type Verdict, Writes } from "./writes";
import type {
  Adopted,
  Born,
  Deferred,
  Delta,
  Fence,
  Lowered,
  Prepared as Carried,
  Rendered,
  Snapshot,
  Written,
} from "../../../../docs/spec/fields/log.yaml";
import type { Write } from "../../../../docs/spec/fields/hosted.yaml";
import type { Added } from "../../../../docs/spec/sync/keys.yaml";
import type { Forward as ForwardLaw } from "../../../../docs/spec/sync/push.yaml";
import type {
  Admitted,
  Calls,
  Runs,
  Transport as ReplayTransport,
} from "../../../../docs/spec/mutations/replay.yaml";

/**
 * A replicated mutation as its builder's implementation receives it: the typed overload has
 * already checked the handler against the definition's validators, so only its presence matters.
 */
export type MutationDefinition<Ctx> = {
  args?: PropertyValidators | GenericValidator | void;
  returns?: PropertyValidators | GenericValidator | void;
  handler: (ctx: Ctx, ...args: never) => unknown;
};

/** {@link Rendered}: a merge's row as its view's cuts render it, rendered once for its push and its store. */
interface Merged {
  readonly value: Value | undefined;
  readonly digest: string;
  readonly unmoved: boolean;
  readonly held: Value | undefined;
}

type MutationHandler = (ctx: MutationCtx, args: Record<string, unknown>) => unknown;
type Ctx = GenericMutationCtx<GenericDataModel>;
export type Logged = FunctionReturnType<
  Installation["component"]["fields"]["push"]
>["records"][number];
type Pushing = FunctionArgs<Installation["component"]["fields"]["push"]>;
export type Logging = Pushing["records"][number] & Pick<Pushing, "tails">;
/** {@link Snapshot} */
export interface Logs {
  readonly logged?: Logged;
  readonly handed: ReadonlyMap<string, Handed>;
}
type MutationTransport = Infer<ReturnType<typeof mutationTransportValidator>>;

/**
 * Registers one replicated mutation: the application's function, a hosted run with exactly the
 * arguments and return value it declared, and beside it, for the generated module to export
 * (`Transport`), the internal mutation that runs the same handler for a device's record or a
 * nested call inside another replicated mutation's run ({@link ReplayTransport}).
 */
export function replicatedMutation<Visibility extends FunctionVisibility, Definition>(
  base: MutationBuilder<GenericDataModel, Visibility>,
  installation: Installation,
  definition: MutationDefinition<Definition>,
): RegisteredMutation<Visibility, never, unknown> {
  // The overload typed the handler's context by the application's data model; the projected
  // context built here is dynamic, so the handler takes it as the generic one.
  const handler = definition.handler as MutationHandler;
  const args = asObjectValidator(definition.args ?? {});
  if (args.kind !== "object") {
    throw new EmbeddedDefinitionError("Embedded mutation arguments must be an object validator.");
  }
  if (Object.hasOwn(args.fields, Transport.FIELD)) {
    throw new EmbeddedDefinitionError(`Embedded mutation argument ${Transport.FIELD} is reserved.`);
  }
  const declared = new Declared(args.fields, definition.returns ?? undefined);
  const run = new Mutation(installation, handler, declared);
  const registered = base({
    get args() {
      return declared.redacted;
    },
    get returns() {
      return declared.returned;
    },
    handler: (ctx: Ctx, authored: Record<string, unknown>) => {
      declared.sealed.ensure(authored);
      return run.hosted(Meter.guard(ctx), authored);
    },
  });
  const replayable = "isPublic" in registered && registered.isPublic === true;
  const transport = internalMutationGeneric({
    get args() {
      return declared.transport;
    },
    handler: async (
      ctx: Ctx,
      {
        [Transport.FIELD]: transport,
        ...authored
      }: Record<string, unknown> & { [Transport.FIELD]: MutationTransport },
    ): Promise<Replayed | Pending | Joined | Forwarded> => {
      declared.sealed.ensure(authored);
      const room =
        "replay" in transport
          ? transport.replay.room
          : "join" in transport
            ? transport.join.room
            : undefined;
      const opened: Opened = {
        count: "replay" in transport ? 1 : 0,
        ...(room === undefined ? {} : { room }),
      };
      const guarded = Transport.ctx(
        Meter.guard(
          ctx,
          opened,
          "replay" in transport ? [installation.component.fields.admit] : [],
        ),
        replayable ? "public" : "internal",
      );
      if ("join" in transport) return await run.joined(guarded, authored, transport.join, opened);
      const { name } = await guarded.meta.getFunctionMetadata();
      // A device calls only public functions, so its record names no internal one.
      if (!replayable)
        throw hostedError(
          "EMBEDDED_UNSUPPORTED",
          `Embedded mutation replication cannot invoke internal mutation ${name}.`,
        );
      if ("forward" in transport) return await run.forwarded(guarded, authored);
      const { replay } = transport;
      return await run.replay(
        guarded,
        name,
        authored,
        {
          ...replay,
          written: new Set(replay.written.map(({ table, rowId }) => `${table}\u0000${rowId}`)),
          woken: new Map(replay.woken.map(({ field, job }) => [field, job])),
        },
        opened,
      );
    },
  });
  const described = Object.assign(registered, {
    __embeddedHandler: definition.handler,
    __embeddedPlacement: "replicated" as const,
    [Transport.KEY]: transport,
    ...(replayable ? { [Transport.REPLAY]: run } : {}),
  });
  return Object.defineProperty(described, "__embeddedDeclared", { get: () => declared.kinds });
}

/** {@link Write}, {@link Written} */
export class Mutation {
  constructor(
    readonly installation: Installation,
    private readonly handler: MutationHandler,
    private readonly declaration: Declared,
  ) {}

  /** The arguments' validator as Convex registers them. */
  get args(): ValidatorJSON {
    return this.declaration.args;
  }

  /** Each argument declared a collaborative whole value (`e.text()`, `e.rich()`), by its kind:
   * the argument a record's held field names is one of these. */
  get declared(): Readonly<Record<string, string>> {
    return this.declaration.kinds;
  }

  /** {@link Added}: the deployment's own run never decides membership. */
  async hosted(ctx: Ctx, authored: Record<string, unknown>): Promise<unknown> {
    const { result, capture } = await this.#hosted(ctx, authored);
    if (capture.touches(this.installation.memberships))
      throw hostedError(
        "EMBEDDED_PENDING",
        "a membership is inserted, deleted or moved only by a member's device, which signs its keyring",
      );
    return result;
  }

  /** {@link ForwardLaw}, {@link Added} */
  async forwarded(ctx: Ctx, authored: Record<string, unknown>): Promise<Forwarded> {
    const { result, capture } = await this.#hosted(ctx, authored);
    if (capture.touches(this.installation.memberships))
      throw hostedError(
        "EMBEDDED_PENDING",
        "a device's call that inserts, deletes or moves a membership runs on the device once it holds what it reads",
      );
    const value = result === undefined ? null : result;
    const refused = this.#refusal(value, capture);
    if (refused !== undefined) throw hostedError("EMBEDDED_INVALID_ARGUMENT", refused);
    return { value };
  }

  async #hosted(
    ctx: Ctx,
    authored: Record<string, unknown>,
  ): Promise<{ result: unknown; capture: Capture }> {
    const { component } = this.installation;
    const run = new Run(ctx, this.installation, undefined);
    try {
      const result = await run.handle(this.handler, authored);
      await run.settle();
      const author = new Writes(run.capture, this.installation);
      const writes = await author.entries();
      await run.close();
      const bump = run.capture.fenced();
      const logged = writes.filter(
        ({ inserted, kind }) => !inserted && HeldKind.decode(kind) === undefined,
      );
      const renders: { table: string; rowId: string; field: string; value: unknown }[] = [];
      const wakes = new Map<string, Wake>();
      for (const { table, rowId, field, ref, value, inserted, kind: declared } of writes) {
        const kind = HeldKind.decode(declared);
        if (inserted || kind === undefined) continue;
        const row = await run.capture.base(table, rowId);
        const entry = entryOf(row, field);
        const written = value ?? Schema.empty(kind) ?? null;
        const hosted = await ctx.runMutation(component.chunks.hosted, {
          field: ref,
          table,
          rowId,
          name: field,
          kind,
          value: valueOf(row, field, kind),
          ...(entry === undefined ? {} : { entry }),
          written,
        });
        if (hosted === null) renders.push({ table, rowId, field, value: written });
        else {
          const key = `${table}\u0000${rowId}`;
          const wake = wakes.get(key) ?? { table, rowId, fields: [] };
          wake.fields.push({ field: ref, name: field });
          wakes.set(key, wake);
        }
      }
      for (const wake of wakes.values()) await new Settles(ctx.scheduler).row(wake);
      const appended =
        logged.length === 0 && bump.length === 0
          ? { logged: [], named: [], woken: [] }
          : await ctx.runMutation(component.fields.hosted, {
              writes: await Promise.all(logged.map(async (write) => await author.hosting(write))),
              bump,
            });
      if (appended !== null) run.capture.lineages.hand(appended.named, []);
      const logs = new Map((appended?.logged ?? []).map((entry) => [entry.field, entry]));
      const woken = new Set(appended?.woken);
      const stamped: { log: string; digest: string; raises: boolean }[] = [];
      for (const { table, rowId, field, ref, value } of logged) {
        const log = logs.get(ref);
        const row = await run.capture.base(table, rowId);
        const stored =
          log === undefined || row === null
            ? value
            : await this.#rendered(run.capture, row, table, field, log.cuts);
        renders.push({ table, rowId, field, value: stored });
        const digest = hashValue(Domain.PLAIN, stored ?? null);
        if (log !== undefined && digest !== log.digest)
          stamped.push({ log: log.log, digest, raises: false });
        if (woken.has(ref)) await new Settles(ctx.scheduler).field(ref);
      }
      await run.capture.render(renders);
      await run.capture.unseat();
      if (stamped.length > 0) await ctx.runMutation(component.fields.rendered, { writes: stamped });
      return { result, capture: run.capture };
    } catch (error) {
      // A run past a Convex limit is refused typed, naming the limit, as a device's is.
      throw (await new Meter(ctx).refuse(error)) ?? error;
    }
  }

  async joined(
    ctx: Ctx,
    authored: Record<string, unknown>,
    join: Join,
    opened: Opened,
  ): Promise<Joined> {
    const run = new Run(ctx, this.installation, undefined, join, opened);
    const handled = await run.handle(this.handler, authored);
    const value = handled === undefined ? null : handled;
    // Convex checks a nested call's return value after its subtransaction commits, so a value its
    // validator refuses keeps the call's writes: the rows keep them, and the refusal goes back.
    const refused = this.#refusal(value, run.capture);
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
   * whole value a held field's head or a field row's lowered view rewrote ({@link Lowered}), which
   * the replay validates as Convex validates a call's own.
   */
  handed(
    authored: Record<string, unknown>,
    heads: readonly { argument?: string; expected?: unknown }[] | undefined,
    fields: readonly PushedField[],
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
    for (const { argument, expected } of fields) {
      if (argument === undefined || expected === undefined) continue;
      if (!Object.hasOwn(handed, argument))
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", `a field row's argument ${argument} unsent`);
      rewrite(argument, expected);
    }
    return handed;
  }

  #refusal(value: unknown, ids: HostedIds): string | undefined {
    const { returns } = this.declaration;
    if (returns === undefined) return undefined;
    try {
      validateJson(value, returns, "return value", ids);
      return undefined;
    } catch (error) {
      return errorMessage(error);
    }
  }

  /** {@link Carried}: the held field's value as the record's row holds it, `render(S)` as the
   * push's check read it on this transaction's snapshot. */
  async #stored(
    ctx: Ctx,
    capture: Capture,
    { table, rowId, name }: { table: string; rowId: string; name: string },
  ): Promise<Value> {
    const kind = this.installation.kinds.get(table)?.get(name);
    if (kind === undefined) throw hostedError("EMBEDDED_INVARIANT", `${table}.${name} is held`);
    const id = ctx.db.normalizeId(table, rowId);
    return valueOf(id === null ? null : await capture.row(table, id), name, kind);
  }

  /** {@link Admitted}, {@link Deferred}, {@link Rendered}, {@link Fence}, {@link Born} */
  async replay(
    ctx: Ctx,
    functionName: string,
    authored: Record<string, unknown>,
    replay: Replaying,
    opened: Opened,
    log?: (record?: Logging) => Promise<Logs>,
    marks?: Marks,
  ): Promise<Replayed | Pending> {
    const { component } = this.installation;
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
      this.installation,
      { replay, files, ...(log === undefined ? {} : { log: async () => (await log()).handed }) },
      undefined,
      opened,
    );
    for (const head of replay.heads ?? [])
      run.capture.head(
        head.table,
        head.rowId,
        head.name,
        head.read === undefined ? await this.#stored(ctx, run.capture, head) : head.read,
      );
    const handed = this.handed(authored, replay.heads, pushed.fields);
    if (handed !== authored)
      validateJson(handed, this.args, "args", {
        holds: (table, id) => ctx.db.normalizeId(table, id) !== null,
      });
    await Tagged.run(pushed.randomSeed, async () => {
      const began = marks?.now() ?? 0;
      await run.handle(this.handler, handed);
      marks?.add("handler", began);
      const settling = marks?.now() ?? 0;
      await run.settle();
      marks?.add("settle", settling);
    });
    run.schedules.finish();
    run.uploads.finish();
    const capture = run.capture;
    const inserts = Inserts.match(pushed.inserts, capture.ledger.inserts());
    const hosted = new Map(
      inserts.taken.flatMap(({ table, id, localId }) =>
        localId === undefined ? [] : [[`${table}\u0000${localId}`, id] as const],
      ),
    );
    for (const { table, id, localId } of inserts.taken)
      if (localId !== undefined) capture.lineages.inserted(table, id, localId);
    const author = new Writes(capture, this.installation);
    const names = (table: string, rowId: string): string =>
      hosted.get(`${table}\u0000${rowId}`) ?? rowId;
    const verdicts = await author.verdicts(pushed.fields, names);
    const joined = run.joined;
    await run.close();
    const rendering = this.#rendering(capture, verdicts, run, joined);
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
    for (const { ref } of [...verdicts, ...(run.source?.adopted ?? [])])
      if (!replay.woken.has(ref) && !fresh.has(ref))
        fresh.set(ref, await new Settles(ctx.scheduler).field(ref));
    const woken = (ref: string): string | undefined => replay.woken.get(ref) ?? fresh.get(ref);
    const args: Logging = {
      writer,
      ...(identity === undefined ? {} : { identity }),
      root: replay.replicaRoot,
      envelope: Envelopes.of(replay.replicaId, contractId, {
        ...pushed,
        args: authored,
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
        inserts: inserts.taken.map(({ ordinal, table, id }) => ({ ordinal, table, id })),
        schedules: run.schedules.list().map((id, ordinal) => ({ ordinal, id })),
        uploads: run.uploads.list().map((url, ordinal) => ({ ordinal, url })),
        revisions: run.revisions.named(),
      },
      inserted: inserts.taken.flatMap(({ ordinal, table, id, localId }) =>
        localId === undefined ? [] : [{ table, id, ordinal, lineage: localId }],
      ),
      seq: replay.seq,
      fields: await Promise.all(
        verdicts.map(async (verdict) => {
          const cuts = viewed.get(verdict);
          return Mutation.#field(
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
      fence: rendering ? [] : named.filter(({ table, rowId }) => capture.handed(table, rowId)),
      bump: capture.fenced(),
      tails: Mutation.#handed(run.source?.tails(names) ?? [], verdicts, replay.replicaId),
      adopted: (run.source?.adopted ?? []).map(({ table, rowId, field, ref, kind, step }) => ({
        field: ref,
        owner: { table, rowId, name: field },
        kind,
        step,
      })),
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
    const heads = (replay.heads ?? []).map(({ table, rowId, name, digest: expected, moved }) => {
      const written = [...capture.ledger.written(table, rowId)].find(([field]) => field === name);
      const left = written?.[1];
      if (left === undefined || left === null)
        return {
          table,
          rowId,
          name,
          ...(moved === true ? { kept: true as const } : {}),
        };
      return {
        table,
        rowId,
        name,
        ...(digest(left) === expected ? {} : { written: left }),
      };
    });
    const left = async () => ({
      ...(replay.heads === undefined ? {} : { heads }),
      rows: await capture.changes(
        new Digests(
          pushed.rows,
          new Map(
            inserts.taken.flatMap(({ id, localId }) =>
              localId === undefined ? [] : [[id, localId] as const],
            ),
          ),
        ),
      ),
      written: [...capture.ledger.rows()].flatMap(({ table, id, plain }) =>
        rendering || plain ? [{ table, rowId: id }] : [],
      ),
      named: capture.lineages.learned(replay.named),
      numbers: capture.lineages.numbers,
      unmetered: run.unmetered,
      contexts: opened.count,
    });
    if (prepared?.defers === true && !rendering) return { deferred, ...(await left()) };
    const logged =
      log === undefined
        ? (
            await ctx.runMutation(component.fields.push, {
              ...Mutation.pushing([args]),
              admission: replay.admission,
            })
          ).records[0]
        : (await log(args)).logged;
    if (logged === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "a field push answered no record");
    const digests = new Map<string, string>();
    if (rendering) {
      const writes = await this.#store(capture, verdicts, logged.rendered, digests, merged);
      await capture.unseat();
      if (writes.length > 0) await ctx.runMutation(component.fields.rendered, { writes });
    }
    return Mutation.logged({ deferred, ...(await left()) }, logged, digests);
  }

  /** {@link Delta}: one `fields.push` of `records`, handed each field's tail once. */
  static pushing<Record extends Pick<Pushing, "tails">>(
    this: void,
    records: readonly Record[],
  ): { records: Omit<Record, "tails">[]; tails: Pushing["tails"] } {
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
    { deferred, ...left }: Pending,
    { rendered: _, tails, born, ...answered }: Logged,
    digests: ReadonlyMap<string, string> = new Map(),
  ): Replayed {
    const births = new Set(born);
    const viewed = new Map(deferred.fresh.map(({ field, tail }) => [field, new Handed(tail)]));
    return {
      ...answered,
      ...left,
      tails: Mutation.#fresh(viewed, tails).map(({ field, tail }) => {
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

  /** {@link Deferred} */
  #rendering(capture: Capture, verdicts: readonly Verdict[], run: Run, joined: boolean): boolean {
    return (
      joined ||
      run.revisions.named().length > 0 ||
      verdicts.some(
        ({ verdict, table, rowId }) => verdict === "head" || capture.transacted(table, rowId),
      )
    );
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
    if (verdict.verdict === "refused" || verdict.inserted) return undefined;
    const row = await capture.base(verdict.table, verdict.rowId);
    if (row === null) return undefined;
    const value = fieldValue(row, verdict.field);
    const [moved = []] = await capture.lineages.ids(verdict.table, verdict.field, [value]);
    if (moved.length > 0) return undefined;
    if (cuts === undefined) return value === undefined ? {} : { value };
    const rendered = await this.#rendered(capture, row, verdict.table, verdict.field, cuts);
    const digest = hashValue(Domain.PLAIN, rendered ?? null);
    const unmoved =
      digest === (source?.digest(verdict.ref, value) ?? hashValue(Domain.PLAIN, value ?? null));
    merged.set(verdict.ref, { value: rendered, digest, unmoved, held: value });
    return { digest, unmoved };
  }

  static #field(
    this: void,
    verdict: Verdict,
    started: boolean,
    hosting: Hosting | undefined,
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
      ...(verdict.verdict !== "refused" && verdict.inserted
        ? { digest: hashValue(Domain.PLAIN, verdict.value ?? null) }
        : {}),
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
      if (verdict.verdict === "refused" || verdict.inserted) continue;
      const { table, rowId, field, ref } = verdict;
      const row = await capture.base(table, rowId);
      if (row === null) continue;
      const entry = held.get(ref);
      const kept = merged.get(ref);
      const value =
        kept === undefined
          ? await this.#rendered(capture, row, table, field, entry?.cuts ?? [])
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

  async #rendered(
    capture: Capture,
    row: GenericDocument,
    table: string,
    field: string,
    cuts: readonly Cut[],
  ): Promise<Value | undefined> {
    const moved = Cuts.apply(fieldValue(row, field), cuts);
    return moved === undefined ? undefined : await capture.lineages.hosted(table, field, moved);
  }
}
