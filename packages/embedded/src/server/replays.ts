import { Rows } from "../lib/rows";
import { Loaded } from "../component/loaded";
import { Cells } from "../lib/cells";
import { Hex } from "../lib/hex";
import { Watched } from "./watched";
import { Tagged } from "./tagged";
import { ConvexError, type Infer, type Value, type ValidatorJSON } from "convex/values";
import { internalMutationGeneric } from "convex/server";
import type { GenericDataModel, GenericMutationCtx, RegisteredMutation } from "convex/server";

import type { Append } from "../component/keyring";
import type { Stood } from "../component/carrier";
import { Meter, type Opened } from "../component/meter";
import type { Beyond } from "../component/pushed";
import { keptRows } from "../component/sequenced/claim";
import { type Cut } from "../component/sequenced/cut";
import { Tail, type Tailed } from "../component/sequenced/tail";
import { Domain } from "../lib/domain";
import { hostedError, inadmissible, unwound } from "../lib/error";
import { Limit } from "../lib/limit";
import { LIMITS } from "../lib/limits";
import { Lineages } from "./lineage";
import { Forwards } from "./forwards";
import { DocumentSize } from "../lib/size";
import { hashValue } from "../lib/hash";
import { worded, validateJson } from "../client/validate";
import { Returned } from "../lib/returned";
import { Walked } from "./walked";
import { EMBEDDED } from "../schema/embedded";
import { Roots } from "./roots";
import { fieldValue } from "../schema/field";
import { ReplicaName } from "../component/replicaname";
import { equalValues } from "../sequence/values";
import {
  type Forwarded,
  type Join,
  type Joined,
  mutationTransportCrossing,
  type mutationTransportValidator,
  type Pushed,
  type PushedField,
  type HeldValue,
  type HostedRow,
  type Step,
  type Stepped,
  keptCrossing,
  transportedCrossing,
} from "./batch";
import type { HeldLeft } from "../component/chunked/heads";
import { type Expected, Matched } from "./matched";
import type { Refused } from "../component/sequenced/answers";
import { Lineage } from "../component/sequenced/lineage";
import { Nest } from "./nest";
import { Bases } from "./bases";
import type { Recorder, Render } from "./recorder";
import type { Installation } from "./installation";
import { Principal } from "./principal";
import { Digests } from "./digests";
import { Same } from "./same";
import { digest } from "../component/chunked/version";
import { Respelled as Names } from "./respelled";
import { HeldKind } from "./held";
import { Inserts } from "./inserts";
import { Taken } from "../component/sequenced/taken";
import { Run } from "./run";
import { Snapped } from "./snapped";
import { Swaps } from "./swaps";
import type { Mutation } from "./mutation";
import { Paged } from "./paged";
import { Settles, disclosedOf } from "./settles";
import { Transport } from "./transport";
import { record as recordOf } from "../lib/record";
import { Runs } from "./runs";
import { decodeValue } from "../runtime/context/values";
import { Unfiled } from "../component/unfiled";
import type { RoomPush } from "../component/room";
import { type Entry, type Hosted, type Verdict, Writes } from "./writes";
import { emptyValue, unnamedValue } from "../sequence/schema";
import type {
  Born,
  Hold,
  Prepared as Carried,
  Reads as Needed,
  Removed,
  Rendered,
  Contained,
  Settled,
} from "../../../../docs/spec/fields/log.yaml";
import type { Bounded } from "../../../../docs/spec/runtime/kernel.yaml";
import type { Unnamed } from "../../../../docs/spec/fields/hosted.yaml";
import type { Respelled } from "../../../../docs/spec/fields/lineage.yaml";
import type { Versioned } from "../../../../docs/spec/fields/merge.yaml";
import type {
  Borne,
  Invited,
  Forwarded as ForwardedRule,
} from "../../../../docs/spec/sync/keys.yaml";
import type { Audience, Rooted } from "../../../../docs/spec/fields/sealed.yaml";
import type {
  Scope,
  Superseded as SupersededLaw,
  Headed,
} from "../../../../docs/spec/sync/peers.yaml";
import type { Forward as ForwardLaw } from "../../../../docs/spec/sync/push.yaml";
import type { Restart } from "../../../../docs/spec/fields/base.yaml";
import type {
  Admitted,
  Argued,
  Calls,
  Transport as ReplayTransport,
} from "../../../../docs/spec/mutations/replay.yaml";

/** {@link Respelled}: a run's hosted ids spelled as their devices minted them, and those minted ids. */
interface Unspelled {
  readonly spelling: Names;
  readonly minted: ReadonlySet<string>;
  /** Each hosted id by the id its device minted. */
  readonly spelled: ReadonlyMap<string, string>;
}

/** {@link Contained} */
interface Named {
  readonly table: string;
  readonly rowId: string;
  readonly field: string;
}
interface Moved extends Named {
  readonly value: Value;
  readonly argument: string;
  readonly at: number;
}

/** {@link Rendered}: a merge's row as its view's cuts render it, rendered once for its push and its store. */
interface Merged {
  readonly value: Value | undefined;
  readonly digest: string;
  readonly unmoved: boolean;
  readonly held: Value | undefined;
}

type Ctx = GenericMutationCtx<GenericDataModel>;
type Ran = Stepped;
export type LogEntry = Ran["push"];
/**
 * A replicated mutation's transport: the internal mutation that runs the same handler for a
 * device's record or a nested call inside another replicated mutation's run
 * ({@link ReplayTransport}).
 */
export class Replays {
  /** {@link Contained} */
  static readonly #unwritten: Refused = {
    code: "EMBEDDED_REJECTED",
    reason: "The field changed since this call was made, and the call did not write its new value.",
  };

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

  /** docs/spec/fields/sealed.yaml, Rooted */
  invalid(ctx: Ctx, authored: unknown): boolean {
    const lineages = this.#lineages(ctx);
    return this.mutation.declaration.sealed.invalid(recordOf(authored) ?? {}, (table, id) =>
      lineages.takes(table, id),
    );
  }

  /** {@link Argued}; docs/spec/storage/ids.md, Spelled */
  #lineages(ctx: Ctx): Lineages {
    return new Lineages(ctx, this.mutation.installation, {
      get: async (_table, id) => await ctx.db.get(id),
    });
  }

  registered(): RegisteredMutation<"internal", Record<string, unknown>, unknown> {
    const declared = this.mutation.declaration;
    return internalMutationGeneric({
      get args() {
        return declared.transport;
      },
      handler: async (
        ctx: Ctx,
        {
          [Transport.FIELD]: crossed,
          [Transport.ARGS]: authored,
        }: { [Transport.FIELD]: unknown; [Transport.ARGS]: unknown },
      ): Promise<unknown> =>
        transportedCrossing.encode(
          await this.#handle(ctx, mutationTransportCrossing.decode(crossed), authored),
        ),
    });
  }

  async #handle(
    ctx: Ctx,
    transport: Infer<ReturnType<typeof mutationTransportValidator>>,
    sent: unknown,
  ): Promise<Joined | Forwarded> {
    const { installation } = this.mutation;
    const authored = this.mutation.declaration.argued(sent);
    try {
      validateJson(authored, this.mutation.args, worded.argument, this.#lineages(ctx));
    } catch (error) {
      throw "join" in transport ? Nest.thrown(error, transport.join.token, undefined, "") : error;
    }
    const opened: Opened = { count: 0, state: { kind: "open" } };
    const guarded = Transport.ctx(
      Meter.guard(
        ctx,
        new Loaded(ctx.meta, installation.loads, {
          kind: "handed",
          mask: "join" in transport ? transport.join.loaded : "",
        }),
        opened,
        [],
      ),
      this.replayable ? "public" : "internal",
    );
    if ("join" in transport) return await this.joined(guarded, authored, transport.join, opened);
    if ("probe" in transport) return await this.#probing(guarded, sent, transport.probe, opened);
    const { name } = await guarded.meta.getFunctionMetadata();
    // A device calls only public functions, so its record names no internal one.
    if (!this.replayable)
      throw hostedError(
        "EMBEDDED_UNSUPPORTED",
        `Embedded mutation replication cannot invoke internal mutation ${name}.`,
      );
    return await this.forwarded(guarded, authored, transport);
  }

  /** {@link Contained} */
  async #probing(ctx: Ctx, sent: unknown, step: Step, opened: Opened): Promise<never> {
    await this.replay(ctx, sent, step, opened, new Snapped(ctx, []), true);
    throw hostedError("EMBEDDED_INVARIANT", "a probe of a record's run came to no end");
  }

  /**
   * {@link Invited}: each membership row this record inserted naming its own caller, the
   * application's join, which the record's one `fields.push` admits, in its transaction, as the
   * join that caller filed with the keyring of the audience row it names.
   */
  async #admits(
    ctx: Ctx,
    capture: Recorder,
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
      admits.push({
        principal,
        table: readers.table,
        row: await capture.lineages.lineage(readers.table, audience),
      });
    }
    return admits;
  }

  /** {@link Borne} */
  async #roots(
    ctx: Ctx,
    capture: Recorder,
    roots: NonNullable<Pushed["roots"]>,
    taken: readonly { table: string; id: string }[],
  ): Promise<{ roots: Append[]; stood: Stood[] }> {
    const principal = await Principal.open(ctx);
    if (principal === undefined)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "a keyring is read and written signed in");
    const { installation } = this.mutation;
    const stood = await new Roots(ctx.db).stood(
      installation,
      {
        id: (table, row) => capture.normalized(table, capture.lineages.spelled(row) ?? row),
        get: async (table, id) => await capture.known(table, id),
      },
      principal.name,
      { calls: roots, inserted: taken },
    );
    return { roots: roots.map((call) => ({ principal: principal.name, ...call })), stood };
  }

  /** {@link ForwardLaw} {@link ForwardedRule}; docs/spec/storage/outbox.md, Twice */
  async forwarded(
    ctx: Ctx,
    authored: unknown,
    {
      forward: { crossed, token, ...forward },
    }: Extract<Infer<ReturnType<typeof mutationTransportValidator>>, { forward: unknown }>,
  ): Promise<Forwarded> {
    const answered = await this.#forwarded(ctx, authored, crossed);
    const { component } = this.mutation.installation;
    const kept = await new Forwards(component).file(ctx, { ...forward, outcome: answered });
    if (kept !== null) throw Nest.part(token, keptCrossing.encode(kept));
    return answered;
  }

  async #forwarded(ctx: Ctx, authored: unknown, crossed: boolean): Promise<Forwarded> {
    const { result, capture } = await this.mutation.run(
      ctx,
      authored,
      crossed ? async (ran) => await this.#crossed(ran, authored) : undefined,
    );
    await capture.decides(new Digests(undefined, new Map(), "", new Map()));
    const value = result === undefined ? null : result;
    const refused = this.mutation.refusal(value, capture);
    if (refused !== undefined) throw hostedError("EMBEDDED_INVALID_ARGUMENT", refused);
    return { value };
  }

  /** {@link Restart} */
  async #crossed(capture: Recorder, authored: unknown): Promise<void> {
    const args = typeof authored === "object" && authored !== null ? Object.values(authored) : [];
    const { kinds } = this.mutation.installation;
    for (const { table, id, field, value } of await capture.ledger.merged()) {
      if (kinds.get(table)?.get(field)?.kind === "count") continue;
      if (!args.some((a) => equalValues(a, value))) continue;
      const held = await capture.base(table, id);
      if (held !== null && equalValues(fieldValue(held, field), value)) continue;
      throw hostedError(
        "EMBEDDED_REJECTED",
        `${table}.${field} of ${id} was written from a state its device no longer holds.`,
      );
    }
  }

  async joined(ctx: Ctx, authored: unknown, join: Join, opened: Opened): Promise<Joined> {
    const metered = await Nest.metered(ctx, join.budget);
    const run = new Run(metered, this.mutation.installation, undefined, join, opened);
    if (join.watched === true) run.capture.watch();
    try {
      return await this.#joined(metered, run, authored);
    } catch (error) {
      const modules = (await Loaded.decode(metered)?.delta()) ?? "";
      throw await run.evaluated(() => Nest.thrown(error, join.token, run.capture, modules));
    }
  }

  async #joined(ctx: Ctx, run: Run, authored: unknown): Promise<Joined> {
    await this.mutation.declaration.sealed.ensure(run.capture, authored);
    const handled = await run.handle(
      async (called, args) =>
        new Walked(await this.mutation.handler(called, args), new Returned(), () => undefined)
          .value,
      authored,
    );
    const value = handled === undefined ? null : handled;
    /** {@link Bounded} */
    const crossed = Limit.crossed(value);
    if (crossed !== undefined) {
      const { name } = await ctx.meta.getFunctionMetadata();
      throw inadmissible("limitExceeded", Limit.returned(name, crossed));
    }
    // Convex checks a nested call's return value after its subtransaction commits, so a value its
    // validator refuses keeps the call's writes: the rows keep them, and the refusal goes back.
    const refused = this.mutation.refusal(value, run.capture);
    const answered = await run.answer();
    const read = Watched.listed(run.capture.fields);
    const units = run.capture.lodging([]);
    const asked = run.capture.tally?.asked;
    const joined = {
      ...answered,
      ...(asked === undefined ? {} : { asked }),
      ...(units.length === 0 ? {} : { units }),
      value,
      unmetered: run.unmetered,
      ...(read.length === 0 ? {} : { read }),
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
   * whole value its call hands again (`render(S + ops)`, {@link Carried}) or a field row applied at
   * the head its run reads rewrote ({@link Needed}, {@link Stated}), which the replay validates as
   * Convex validates a call's own.
   */
  handed(
    authored: unknown,
    argued: readonly { argument: string; value: Value }[],
    fields: readonly { argument: string; value: Value }[],
  ): unknown {
    if (argued.length === 0 && fields.length === 0) return authored;
    const sent = recordOf(authored) ?? {};
    let handed = sent;
    const rewrite = (argument: string, expected: unknown) => {
      if (handed === sent) handed = { ...sent };
      handed[argument] = expected;
    };
    for (const { argument, value } of argued) {
      if (!Object.hasOwn(handed, argument))
        throw hostedError("EMBEDDED_INVARIANT", `a held field's argument ${argument} unsent`);
      rewrite(argument, value);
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
  ): Promise<{ at: number; argument: string; value: Value }[]> {
    const out: { at: number; argument: string; value: Value }[] = [];
    if (source === undefined) return out;
    for (const [at, pushed] of fields.entries()) {
      if (pushed.argument === undefined) continue;
      const value = await source.authored(pushed);
      if (value !== undefined) out.push({ at, argument: pushed.argument, value });
    }
    return out;
  }

  /** docs/spec/fields/log.yaml, Prepared */
  static #argued(this: void, pushed: Step["pushed"], handed: unknown) {
    const argued = new Map<string, string>();
    const sent = recordOf(handed) ?? {};
    for (const { argument } of pushed.held ?? [])
      if (argument !== undefined && Object.hasOwn(sent, argument))
        argued.set(argument, digest(sent[argument]));
    return argued;
  }

  /** docs/spec/fields/log.yaml, Prepared */
  static #compared(
    this: void,
    { ledger }: Recorder,
    pushed: Step["pushed"],
    argued: ReadonlyMap<string, string>,
    names: (table: string, rowId: string) => string,
  ): { at: number; digest: string }[] {
    const out: { at: number; digest: string }[] = [];
    for (const [at, { table, rowId, name, argument }] of (pushed.held ?? []).entries()) {
      const sent = argument === undefined ? undefined : argued.get(argument);
      if (sent !== undefined && ledger.changed(table, names(table, rowId), name))
        out.push({ at, digest: sent });
    }
    return out;
  }

  /** {@link Contained} */
  static #changes(
    this: void,
    { ledger }: Recorder,
    fields: readonly Named[],
    names: (table: string, rowId: string) => string,
  ): boolean {
    return fields.some(({ table, rowId, field }) =>
      ledger.changed(table, names(table, rowId), field),
    );
  }

  /** {@link Contained} */
  static #entries(this: void, pushed: Step["pushed"]) {
    return [
      ...(pushed.held ?? []).map(({ table, rowId, name, argument }) => ({
        table,
        rowId,
        field: name,
        argument,
      })),
      ...pushed.fields,
    ];
  }

  /** {@link Contained} */
  static #written(
    this: void,
    { ledger }: Recorder,
    pushed: Step["pushed"],
    names: (table: string, rowId: string) => string,
  ): number[] {
    return Replays.#entries(pushed).flatMap(({ table, rowId, field, argument }, at) =>
      argument !== undefined && ledger.changed(table, names(table, rowId), field) ? [at] : [],
    );
  }

  /** {@link Contained} */
  static #rewritten(
    this: void,
    pushed: Step["pushed"],
    authored: unknown,
    values: readonly { at: number; argument: string; value: Value }[],
  ): Moved[] {
    const sent = recordOf(authored) ?? {};
    const entries = Replays.#entries(pushed);
    return values.flatMap(({ at, argument, value }) => {
      const entry = entries[at];
      if (entry === undefined || digest(sent[argument]) === digest(value)) return [];
      const { table, rowId, field } = entry;
      return [{ table, rowId, field, value, argument, at }];
    });
  }

  /** {@link Contained} {@link Respelled} */
  static async #received(this: void, capture: Recorder, rewritten: readonly Moved[]) {
    const received: Moved[] = [];
    for (const moved of rewritten) {
      const value = decodeValue((await capture.lineages.bind({ value: moved.value })).value);
      if (value === undefined)
        throw hostedError("EMBEDDED_INVARIANT", `${moved.table}.${moved.field} bound to no value`);
      received.push({ ...moved, value });
    }
    return received;
  }

  /** {@link Contained} */
  static async #kept(
    this: void,
    capture: Recorder,
    rewritten: readonly Moved[],
    taken: ReturnType<typeof Inserts.match>["taken"],
  ): Promise<boolean> {
    const names = Replays.#naming(taken);
    const { spelling } = Replays.#unspelled(
      new Map(taken.flatMap(({ id, localId }) => (localId === undefined ? [] : [[id, localId]]))),
    );
    for (const { table, rowId, field, value } of rewritten) {
      const left = await capture.ledger.authored(table, names(table, rowId), field);
      if (
        left?.value === undefined ||
        digest(spelling.written(left.value)) !== digest(spelling.written(value))
      )
        return false;
    }
    return true;
  }

  static #naming(this: void, taken: ReturnType<typeof Inserts.match>["taken"]) {
    const hosted = new Rows<string>();
    for (const { table, id, localId } of taken)
      if (localId !== undefined) hosted.set(table, localId, id);
    return (table: string, rowId: string): string => hosted.get(table, rowId) ?? rowId;
  }

  static #probed(this: void, written: number[]) {
    return unwound({ embeddedProbe: written }, "embeddedProbe");
  }

  /** {@link Contained} */
  async #probe(ctx: Ctx, step: Step): Promise<ReadonlySet<unknown>> {
    try {
      await ctx.runMutation(new Transport(step.functionName).reference<"mutation">(), {
        [Transport.FIELD]: mutationTransportCrossing.encode({ probe: { ...step, args: null } }),
        [Transport.ARGS]: step.args,
      });
    } catch (error) {
      // docs/spec/fields/log.yaml, Contained
      if (Unfiled.decode(error) !== undefined) return new Set();
      const data = error instanceof ConvexError ? recordOf(error.data) : undefined;
      const written = data?.embeddedProbe;
      if (!Array.isArray(written)) throw error;
      return new Set<unknown>(written);
    }
    throw hostedError("EMBEDDED_INVARIANT", "a probe of a record's run committed");
  }

  /** {@link Rooted} */
  async #handled(ctx: Ctx, run: Run, step: Step, authored: unknown, probe: boolean) {
    const { pushed, prepared } = step;
    await this.mutation.declaration.sealed.ensure(run.capture, authored);
    // docs/spec/fields/base.yaml, Restart; docs/spec/fields/log.yaml, Contained
    const hands = !probe && pushed.crossed !== true;
    const argued = hands ? (prepared?.argued ?? []) : [];
    const stated = hands ? await Replays.#authored(run.source, pushed.fields) : [];
    this.handed(authored, argued, stated);
    const held = pushed.held?.length ?? 0;
    const moved = Replays.#rewritten(pushed, authored, [
      ...argued,
      ...stated.map((each) => ({ ...each, at: held + each.at })),
    ]);
    // docs/spec/fields/log.yaml, Contained
    const written =
      prepared !== undefined && (argued.length > 0 || stated.length > 0)
        ? await this.#probe(ctx, step)
        : new Set<unknown>();
    const rewritten = moved.filter(({ at }) => written.has(at));
    const kept = new Set(rewritten);
    const handed = this.handed(authored, rewritten, []);
    const unfiled = (error: Refused, stale = false): unknown =>
      Unfiled.encode({
        kind: "thrown",
        thrown: {
          error,
          ...(stale ? { stale: true as const } : {}),
          audiences: rewritten.length > 0 ? [] : run.capture.cross(),
          files: run.files.claims,
        },
      });
    try {
      validateJson(handed, this.mutation.args, worded.argument, run.capture);
    } catch (error) {
      if (rewritten.length === 0) throw error;
      throw unfiled(Replays.#unwritten);
    }
    run.opens.argue(this.mutation.declaration.sealed.envelopes(handed));
    let received: readonly Moved[] = [];
    try {
      received = await Replays.#received(run.capture, rewritten);
      await new Tagged(pushed.randomSeed).run(async () => {
        try {
          await run.handle(this.mutation.handler, handed);
        } catch (error) {
          throw await run.evaluated(() => Nest.spelled(error));
        }
        await run.settle(false);
      });
    } catch (error) {
      if (rewritten.length > 0) throw unfiled(Replays.#unwritten);
      throw unfiled(await Runs.refusal(ctx, error, await Runs.limit(new Meter(ctx), error)));
    }
    const inserts = Inserts.match(
      new Inserts(pushed.inserts).entries(),
      run.capture.ledger.inserts(),
    );
    run.capture.lineages.took(inserts.taken);
    if (!(await Replays.#kept(run.capture, received, inserts.taken)))
      throw unfiled(Replays.#unwritten);
    if (pushed.crossed === true)
      try {
        await this.#crossed(run.capture, authored);
      } catch (error) {
        throw unfiled(await Runs.refusal(ctx, error, undefined));
      }
    const names = Replays.#naming(inserts.taken);
    if (probe) throw Replays.#probed(Replays.#written(run.capture, pushed, names));
    if (
      Replays.#changes(
        run.capture,
        moved.filter((each) => !kept.has(each)),
        names,
      )
    )
      throw unfiled(Replays.#unwritten, prepared === undefined);
    await new Swaps(run.capture).apply(pushed.sealed ?? [], run.opens);
    await run.settle();
    return { inserts, handed };
  }

  /** {@link Admitted}, {@link Hold}, {@link Rendered}, {@link Born},
   * {@link Unnamed} */
  async replay(
    ctx: Ctx,
    sent: unknown,
    step: Step,
    opened: Opened,
    snapped: Snapped,
    probe = false,
  ): Promise<Ran> {
    const { installation } = this.mutation;
    const authored = this.mutation.declaration.argued(sent);
    const { pushed } = step;
    const writer = ReplicaName.held(step.replicaId).writer.bytes.slice().buffer;
    const { prepared } = step;
    const files = pushed.files.map(({ ordinal, frame, storageId }, at) => ({
      ordinal,
      frame,
      file: prepared === undefined ? { claimed: storageId } : (prepared.files[at] ?? null),
    }));
    const run = new Run(
      ctx,
      installation,
      {
        replay: step,
        files,
        source: (capture) =>
          new Bases(
            ctx,
            installation,
            Bases.named(pushed.fields, ReplicaName.held(step.replicaId).writer.hex),
            async (table: string, field: string, value: Value) =>
              await capture().lineages.hosted(table, field, value),
            (table: string, field: string, value: Value) =>
              capture().lineages.placed(table, field, value),
            (pairs) => capture().lineages.hand(pairs, []),
            async (table: string, rowId: string) => await capture().base(table, rowId),
            new Inserts(pushed.inserts).minted,
            snapped,
            async () => (await Principal.open(ctx))?.key,
          ),
      },
      undefined,
      opened,
    );
    if (pushed.frames !== undefined || pushed.claims !== undefined) run.capture.watch();
    const heldStep = step.held !== undefined;
    if (heldStep) run.capture.defer();
    const { inserts, handed } = await this.#handled(ctx, run, step, authored, probe);
    run.schedules.finish();
    run.uploads.finish();
    const capture = run.capture;
    const admits = await this.#admits(ctx, capture);
    const senders = await capture.senders();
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
    const author = new Writes(capture, this.mutation.installation);
    const names = Replays.#naming(inserts.taken);
    const filed = await Promise.all(
      pushed.fields.map(async (field) => (await run.source?.filed(field)) ?? field),
    );
    const verdicts = await author.verdicts(pushed.fields, names);
    const holding = new Set(
      (pushed.held ?? []).map(({ table, rowId, name }) =>
        Lineage.ref(table, names(table, rowId), name),
      ),
    );
    const entries = await author.entries();
    const unheld: typeof entries = [];
    for (const entry of entries) {
      const { table, rowId, field, ref, kind, value, inserted } = entry;
      if (HeldKind.decode(kind) === undefined || holding.has(ref)) continue;
      const found = inserted ? null : await capture.base(table, rowId);
      // docs/spec/mutations/revisions.yaml, Patch
      if (found !== null && capture.restored(table, rowId, field)) {
        capture.ledger.write(table, rowId, field, fieldValue(found, field) ?? null);
        continue;
      }
      if (found === null || !equalValues(value, fieldValue(found, field))) unheld.push(entry);
    }
    const headed = unheld.some(({ inserted }) => !inserted);
    const starts = entries.filter(
      ({ inserted, kind, value }) =>
        inserted &&
        kind !== undefined &&
        HeldKind.decode(kind) === undefined &&
        unnamedValue(kind, value),
    );
    const joined = run.joined;
    // docs/spec/fields/log.yaml, Collected
    const dropped = capture.dropped.splice(0);
    await run.close();
    const beyond = Replays.#beyond(capture, run);
    const rendering =
      this.#rendering(capture, verdicts, pushed.held ?? [], run, joined, beyond) ||
      unheld.length > 0 ||
      starts.length > 0;
    const named = run.source?.rows ?? [];
    if (rendering) await capture.again(named);
    const started = await this.#started(verdicts, run);
    const written = verdicts.flatMap((verdict) => (verdict.verdict === "refused" ? [] : [verdict]));
    // docs/spec/fields/merge.yaml, Head; docs/spec/fields/log.yaml, Lapsed, Born
    const outcome =
      headed || written.some(({ verdict }) => verdict === "head")
        ? "head"
        : written.length > 0 || (pushed.held?.length ?? 0) > 0
          ? "merge"
          : "none";
    const merged = new Map<string, Merged>();
    const viewed = await this.#viewed(rendering, verdicts, run);
    const fresh = new Map<string, string>();
    const rows = new Rows<string>();
    const wake = async (table: string, rowId: string): Promise<string> => {
      const job = rows.get(table, rowId) ?? (await new Settles(ctx.scheduler).logged(table, rowId));
      rows.set(table, rowId, job);
      return job;
    };
    for (const { table, rowId, ref } of [...verdicts, ...(run.source?.adopted ?? [])]) {
      if (fresh.has(ref)) continue;
      fresh.set(ref, await wake(table, rowId));
    }
    const woken = (ref: string): string | undefined => fresh.get(ref);
    const args: LogEntry = {
      writer,
      root: step.replicaRoot,
      clock: pushed.clock,
      minted: pushed.minted,
      ...(step.moved === undefined ? {} : { moved: step.moved }),
      rows: filed.map(({ row }) => row),
      ...keptRows(pushed),
      acked: step.acked,
      epoch: step.epoch,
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
      ...(pushed.roots === undefined
        ? {}
        : await this.#roots(ctx, capture, pushed.roots, inserts.taken)),
      ...(senders.length === 0 ? {} : await Principal.signs(ctx, senders)),
      ...(pushed.resealed === undefined ? {} : { resealed: pushed.resealed.map(Hex.encode) }),
      ...Replays.#room(capture, pushed, verdicts, {
        plain:
          inserts.taken.length === 0 &&
          run.schedules.list().length === 0 &&
          run.uploads.list().length === 0 &&
          pushed.files.length === 0 &&
          run.removed === 0 &&
          (pushed.held ?? []).length === 0 &&
          verdicts.length === 0 &&
          ![...capture.ledger.rows()].some(({ deleted }) => deleted),
      }),
      seq: step.seq,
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
            filed.some((field) => "second" in field && field.second),
          );
        }),
      ),
      rendering,
      ...(beyond === undefined ? {} : { beyond }),
      tails: Replays.#handed(run.source?.tails(names) ?? [], verdicts, step.replicaId),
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
    let unspelled: Unspelled | undefined;
    const unspelling = (): Unspelled => (unspelled ??= Replays.#unspelled(minted));
    const bornNow = new Rows<true>();
    for (const { table, id } of inserts.taken) bornNow.set(table, id, true);
    const argued = Replays.#argued(pushed, handed);
    const expected = new Map<string, Expected>(
      (pushed.held ?? []).flatMap(({ field, argument, pair }) => {
        // docs/spec/fields/log.yaml, Unlanded
        const seeded = pair !== undefined && pair.control === undefined;
        const handedDigest = argument === undefined || seeded ? undefined : argued.get(argument);
        return handedDigest === undefined ? [] : [[field, { digest: handedDigest }] as const];
      }),
    );
    for (const head of prepared?.expected ?? []) expected.set(head.field, head);
    const leaves: HeldValue[] = [];
    const carried: { table: string; rowId: string; name: string }[] = [];
    let held: Ran["held"];
    const seated = new Cells();
    if (heldStep) {
      // docs/spec/fields/log.yaml, Hold
      if (rendering) await capture.seat();
      const lefts: HeldLeft[] = [];
      for (const entry of pushed.held ?? []) {
        const { name, emptied, field } = entry;
        const table = entry.table;
        const rowId = names(table, entry.rowId);
        seated.add(table, rowId, name);
        const value = (await capture.ledger.left(table, rowId, name))?.value;
        if (value !== undefined && value !== null) {
          carried.push({ table, rowId, name });
          if (bornNow.has(table, rowId)) leaves.push({ table, rowId, name, value });
        }
        lefts.push({
          ...entry,
          rowId,
          left: await this.#left(
            capture,
            { table, rowId, name },
            emptied,
            expected.get(field),
            unspelling,
          ),
        });
      }
      const named = new Cells();
      for (const { table, rowId, name } of leaves) named.add(table, rowId, name);
      for (const { table, id } of inserts.taken)
        for (const [name, kind] of installation.kinds.get(table) ?? []) {
          if (HeldKind.decode(kind) === undefined || named.has(table, id, name)) continue;
          const value = (await capture.ledger.left(table, id, name))?.value;
          if (value !== undefined && value !== null) leaves.push({ table, rowId: id, name, value });
        }
      held = {
        wrote: [...capture.ledger.rows()].map(({ table, id }) => ({ table, rowId: id })),
        held: lefts,
        left: leaves,
        spelled:
          lefts.length === 0
            ? []
            : [...unspelling().spelled].map(([id, lineage]) => ({ id, lineage })),
        gone: [...capture.ledger.rows()].flatMap(({ table, id, deleted }) =>
          deleted ? [{ table, rowId: id }] : [],
        ),
      };
    }
    const digests = new Digests(pushed.rows, minted, pushed.randomSeed, placed);
    await capture.decides(digests);
    const changes = await capture.changes(digests);
    const same = Same.encode(digests.places);
    let outweighed: string[] = [];
    if (rendering) {
      await this.#rendered(capture, verdicts, merged);
      const folds = await this.#folds(ctx, capture, unheld, carried);
      outweighed = folds.outweighed;
      if (held !== undefined && folds.hosted.length > 0) held = { ...held, hosted: folds.hosted };
    }
    const owing = capture.release().flatMap((each) => {
      // docs/spec/mutations/nested.yaml, Seated; docs/spec/fields/log.yaml, Inserted
      const own = Object.entries(each.plain).filter(
        ([name]) => bornNow.has(each.table, each.id) || !seated.has(each.table, each.id, name),
      );
      return own.length === 0 ? [] : [{ each, own }];
    });
    const owed = owing.map(({ each: { table, id, bytes }, own }) => ({
      table,
      id,
      set: Object.fromEntries(own.filter(([, value]) => value !== undefined)),
      unset: own.flatMap(([name, value]) => (value === undefined ? [name] : [])),
      bytes,
    }));
    await run.owe(
      owing.map(({ each }) => each),
      rendering
        ? (pushed.held ?? []).map(({ table, rowId }) => ({ table, rowId: names(table, rowId) }))
        : [],
    );
    const refiled = capture.refiled();
    const born = inserts.taken.flatMap(({ table, id }) => {
      const left = capture.left(table, id);
      return left === undefined ? [] : [{ table, rowId: id, left }];
    });
    // docs/spec/fields/feeds.yaml, Birth
    const births = born.flatMap(({ table, rowId, left }) => {
      const digests = [...(installation.kinds.get(table) ?? [])].map(([name, kind]) => ({
        name,
        digest: disclosedOf(left, name, HeldKind.decode(kind)),
      }));
      return digests.length === 0 ? [] : [{ table, rowId, digests }];
    });
    return {
      push: births.length === 0 ? args : { ...args, births: Paged.encode(births) },
      kinds: verdicts.map(({ ref, kind }) => ({ field: ref, kind })),
      digests: [...merged].map(([field, { digest }]) => ({ field, digest })),
      rows: changes,
      ...(same.length === 0 ? {} : { same }),
      contexts: opened.count,
      dropped,
      ...(held === undefined ? {} : { held }),
      born: born.map(({ table, rowId, left }) => {
        const kinds = installation.kinds.get(table);
        const row = Object.fromEntries(
          Object.entries(left).filter(([name]) => name === EMBEDDED || kinds?.has(name) === true),
        );
        return { table, rowId, row, bytes: DocumentSize.value(left) };
      }),
      ...(refiled.length === 0 ? {} : { refiled }),
      ...(outweighed.length === 0 ? {} : { outweighed }),
      owed,
      argued: Replays.#compared(capture, pushed, argued, names),
      files: run.files.claims,
      audiences: capture.cross().map(({ table, row, refuse, message }) => ({
        table,
        row,
        refuse: [...refuse],
        message,
      })),
    };
  }

  /** {@link Rendered} */
  async #rendered(
    capture: Recorder,
    verdicts: readonly Verdict[],
    merged: ReadonlyMap<string, Merged>,
  ): Promise<void> {
    const renders: Render[] = [];
    for (const { ref, table, rowId, field } of verdicts) {
      const kept = merged.get(ref);
      if (kept === undefined) continue;
      renders.push({
        table,
        rowId,
        field,
        value: kept.value,
        compared: { held: kept.held, unmoved: kept.unmoved },
      });
    }
    await capture.render(renders);
  }

  /** `carried`: the held fields `Call.#enter` writes back over their seats ({@link Versioned}).
   * Answers the rows the hosted writes logged (docs/spec/fields/merge.yaml, Cut). */
  async #folds(
    ctx: Ctx,
    capture: Recorder,
    unheld: readonly Entry[] = [],
    carried: readonly { table: string; rowId: string; name: string }[] = [],
  ): Promise<{ hosted: HostedRow[]; outweighed: string[] }> {
    const { renders, hosted, outweighed } = await this.mutation.hold(ctx, capture, unheld);
    await capture.render(renders);
    capture.leave(carried);
    await capture.unseat();
    return { hosted, outweighed };
  }

  /** {@link Carried}, {@link Respelled}, {@link Removed}: what the handler left of a held field it
   * names, as `fields:push` judges it: its value only where its digests match none expected. */
  async #left(
    capture: Recorder,
    place: { table: string; rowId: string; name: string },
    emptied: true | undefined,
    head: Expected | undefined,
    unspelling: () => Unspelled,
  ): Promise<HeldLeft["left"]> {
    const { table, rowId, name } = place;
    const held = (await capture.ledger.left(table, rowId, name))?.value;
    const left = held === null && emptied !== true ? this.#empty(table, name) : held;
    if (left === null) return { kind: "removed" };
    if (left === undefined) return { kind: "unwritten" };
    if (emptied === true && head !== undefined && equalValues(left, this.#empty(table, name)))
      return { kind: "wrote", digest: head.digest };
    const { spelling, minted } = unspelling();
    const minting = spelling.written(left);
    const wrote = {
      digest: capture.digest(table, rowId, name, left),
      ...(minting === left ? {} : { spelled: digest(minting) }),
      ...(Replays.#names(left, minted) ? { names: true as const } : {}),
    };
    return {
      kind: "wrote",
      ...wrote,
      ...(head !== undefined && Matched.decode(wrote, head) !== undefined ? {} : { value: left }),
      ...(capture.restored(table, rowId, name) ? { restored: true as const } : {}),
    };
  }

  /**
   * {@link Headed}, {@link SupersededLaw}: what a record's push carries for its rooms: its frames
   * and claims, each scope's row it wrote ({@link Scope}) with the plain fields named (none where it
   * wrote only collaborative fields of it), the room its audience field leaves it in and the
   * envelopes it is left holding ({@link Audience}), so every unit its push renders takes its marks
   * and its cells' sources, a synthesized one where no frame made it; the cells its run read; and
   * whether every write it made is a plain field of an existing row. None for a record that writes
   * no room row.   */
  static #room(
    this: void,
    capture: Recorder,
    pushed: Pick<Pushed, "frames" | "claims">,
    verdicts: readonly Pick<Entry, "table" | "rowId">[],
    { plain }: { plain: boolean },
  ): { room?: RoomPush } {
    const { frames, claims } = pushed;
    const units = capture.lodging(verdicts);
    if (frames === undefined && claims === undefined && units.length === 0) return {};
    return {
      room: {
        ...(frames === undefined ? {} : { frames }),
        ...(claims === undefined ? {} : { claims }),
        ...(frames === undefined && claims === undefined
          ? {}
          : {
              read: [...capture.fields.entries()].map(([table, id, cell]) => ({ table, id, cell })),
            }),
        ...(units.length === 0 ? {} : { units }),
        ...(plain ? { plain: true as const } : {}),
      },
    };
  }

  /** {@link Settled}: a field's whole tail where the record compiles it, else what its write reads. */
  static #handed(
    this: void,
    tails: readonly { field: string; tail: Tailed }[],
    verdicts: readonly Verdict[],
    replicaId: string,
  ): { field: string; tail: Tailed }[] {
    const compiled = new Set(
      verdicts.flatMap(({ ref, verdict }) => (verdict === "head" ? [ref] : [])),
    );
    const writer = ReplicaName.held(replicaId).writer.hex;
    return tails.map(({ field, tail }) => ({
      field,
      tail: compiled.has(field) ? tail : Tail.slim(tail, writer),
    }));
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

  /** {@link Hold} */
  static #beyond(this: void, capture: Recorder, run: Run): Beyond | undefined {
    let plain = 0;
    let deleted = 0;
    for (const touched of capture.ledger.rows()) {
      if (touched.deleted) deleted += 1;
      else if (touched.plain && touched.changed && !touched.inserted) plain += 1;
    }
    const beyond = { plain, deleted, files: run.files.count, removed: run.removed };
    return plain + deleted + beyond.files + beyond.removed === 0 ? undefined : beyond;
  }

  /** {@link Hold}: a record defers where it writes at head nowhere, names no revision and
   * joins no nested call, and names no collaborative row, or one row's whose collaborative fields
   * are its whole effect and which its transaction does not hold. */
  #rendering(
    capture: Recorder,
    verdicts: readonly Verdict[],
    heads: readonly { table: string; rowId: string }[],
    run: Run,
    joined: boolean,
    beyond: Beyond | undefined,
  ): boolean {
    if (joined || heads.length > 0 || run.revisions.named().length > 0) return true;
    const rows = new Rows<true>();
    for (const { verdict, table, rowId } of verdicts) {
      if (verdict === "head" || capture.transacted(table, rowId)) return true;
      rows.set(table, rowId, true);
    }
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
    capture: Recorder,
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

  /** {@link Removed}: the kind's empty value, which a handler's removal of a held field writes
   * over what it read, where the record it replays wrote another value. */
  #empty(table: string, name: string): Value {
    const kind = HeldKind.decode(this.mutation.installation.kinds.get(table)?.get(name));
    const empty = kind === undefined ? undefined : emptyValue(kind);
    if (empty === undefined) throw hostedError("EMBEDDED_INVARIANT", `${table}.${name} is held`);
    return empty;
  }

  /** {@link Respelled}: the ids this run inserted, each hosted id spelled as its device minted it.
   * An id the run found by its lineage was inserted by a record an earlier call settled, which the
   * head already names hosted. */
  static #unspelled(this: void, minted: ReadonlyMap<string, string>): Unspelled {
    return {
      spelling: new Names((id) => minted.get(id)),
      minted: new Set(minted.values()),
      spelled: minted,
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
    second: boolean,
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
            ...(second ? { second } : {}),
          },
        };
    }
  }
}
