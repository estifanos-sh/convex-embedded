import { ConvexError, type Value } from "convex/values";
import {
  type GenericDataModel,
  type GenericDocument,
  type GenericMutationCtx,
  getFunctionName,
} from "convex/server";

import { ReplicaWriter } from "../component/replicawriter";
import { Loaded } from "../component/loaded";
import { Meter } from "../component/meter";
import { type Entry as OutcomeEntry, Outcome } from "../component/outcome";
import type { Dropped } from "../component/sequenced/collect";
import { Lineage } from "../component/sequenced/lineage";
import type { Refused } from "../component/sequenced/answers";
import { digest } from "../component/chunked/version";
import type { HeldLeft, Place } from "../component/chunked/heads";
import { Taken } from "../component/sequenced/taken";
import { Hex } from "../lib/digest";
import { Reader } from "../lib/reader";
import { readEntry } from "../lib/sealed";
import { Seal } from "../lib/seal";
import { hostedError, inadmissible, limited } from "../lib/error";
import { Limit } from "../lib/limit";
import { DocumentSize } from "../lib/size";
import { LIMITS } from "../lib/limits";
import { EMBEDDED, Embedded, type Placement } from "../schema/embedded";
import { Pairs } from "../schema/pairs";
import { decodeValue } from "../runtime/context/values";
import { ReplicaName } from "../component/replicaname";
import { emptyValue } from "../sequence/schema";
import { equalValues } from "../sequence/values";
import { Roots } from "./roots";
import {
  type CrossAnswer,
  type CrossReply,
  type Crossable,
  type CrossingArgs,
  encodeAnswer,
  type Final,
  type Granted,
  type HandedRow,
  type Judgment,
  type Push,
  preparedCrossing,
  routedAnswerCrossing,
  type PushAnswer,
  type Pushed,
  type RecordAnswer,
  type Step,
  type Stepped,
  type Submission,
  type Thrown,
  type Routed,
  routedCrossing,
  steppedCrossing,
} from "./batch";
import { Unfiled } from "../component/unfiled";
import { Digests } from "./digests";
import { Folds } from "./folds";
import { Handed } from "./handed";
import { HeldKind } from "./held";
import { Inserts } from "./inserts";
import type { Installation } from "./installation";
import { Lineages } from "./lineage";
import { Paged } from "./paged";
import { Nest } from "./nest";
import { Principal } from "./principal";
import { ensureReplicated, unplaced } from "./query";
import { Cells } from "../lib/cells";
import { Rows } from "../lib/rows";
import type { Replays } from "./replays";
import { type Ran as Handled, Runs } from "./runs";
import { Same } from "./same";
import { Session } from "./session";
import { Snapped } from "./snapped";
import { Settle } from "./settle";
import { disclosedOf, entryOf, valueOf } from "./settles";
import { Transport } from "./transport";
import type {
  Born,
  Collected,
  Hold,
  Prepared,
  Snapshot,
} from "../../../../docs/spec/fields/log.yaml";
import type { Guarded } from "../../../../docs/spec/runtime/limits/transactions.yaml";
import type { Versioned } from "../../../../docs/spec/fields/merge.yaml";
import type { Aliased, FieldRef, Shared } from "../../../../docs/spec/fields/lineage.yaml";
import type { Reasked } from "../../../../docs/spec/fields/feeds.yaml";
import type { Run } from "../../../../docs/spec/mutations/replay.yaml";
import type {
  Batch as BatchLaw,
  Refused as RefusedLaw,
  Resent as ResentLaw,
  Untyped,
} from "../../../../docs/spec/sync/push.yaml";
import type { Hosted } from "../../../../docs/spec/sync/status.yaml";
import type { Seated } from "../../../../docs/spec/mutations/nested.yaml";
import type { Borne } from "../../../../docs/spec/sync/keys.yaml";
import type { Session as SessionLaw } from "../../../../docs/spec/mutations/admission.yaml";

const PUSH = "embedded:push";
type Ctx = GenericMutationCtx<GenericDataModel>;
type Run = NonNullable<Crossable["run"]>;
/** {@link Hold} */
type Ran =
  | { readonly kind: "answered"; readonly answer: PushAnswer }
  | { readonly kind: "failed"; readonly error: unknown }
  | { readonly kind: "thrown"; readonly thrown: Thrown }
  | { readonly kind: "judged"; readonly judgment: Judgment; readonly admission?: Value };
/** {@link SessionLaw} */
type Caller =
  | { readonly kind: "unread" }
  | { readonly kind: "read"; readonly principal: Principal | undefined };
/** {@link Run}, {@link Hold}, {@link BatchLaw}, {@link Prepared} */
export class Call {
  readonly #snapped: Snapped;
  /** {@link Guarded} */
  readonly #guarded: Ctx;
  /** {@link Born} */
  readonly #inserted = new Rows<true>();
  /** {@link Prepared} */
  readonly #entered = new Rows<GenericDocument>();
  readonly #lineages: Lineages;
  /** {@link SessionLaw} */
  #caller: Caller = { kind: "unread" };

  constructor(
    private readonly ctx: Ctx,
    private readonly session: Session,
    private readonly request: Push,
    private readonly installation: Installation,
  ) {
    for (const { inserts } of request.records)
      for (const { table, localId } of Inserts.decode(inserts))
        this.#inserted.set(table, localId, true);
    this.#snapped = new Snapped(ctx, this.#existing(request.records));
    this.#guarded = Meter.guard(
      ctx,
      new Loaded(ctx.meta, installation.loads, { kind: "handed", mask: "" }),
    );
    this.#lineages = new Lineages(ctx, installation, {
      get: async (table, id) =>
        this.#inserted.has(table, id) ? null : await this.#snapped.row(table, id),
    });
  }

  /** {@link Hold}, {@link BatchLaw} */
  static async push(ctx: Ctx, request: Push, installation: Installation): Promise<PushAnswer> {
    const { call, record, ran } = await Call.#route(ctx, request, installation);
    switch (ran?.kind) {
      case "answered":
        return ran.answer;
      case "failed":
        throw ran.error;
      case "thrown":
      case "judged":
      case undefined:
        return await call.#file(record, ran);
    }
  }

  /** {@link Hold}, {@link RefusedLaw} */
  static async #route(
    ctx: Ctx,
    request: Push,
    installation: Installation,
  ): Promise<{ readonly call: Call; readonly record?: Crossable; readonly ran?: Ran }> {
    const { records: sent, ...push } = request;
    const [pushed] = sent;
    // docs/spec/mutations/admission.yaml, Session
    const reads =
      request.partition !== undefined ||
      (request.retired ?? []).length > 0 ||
      request.from !== undefined ||
      request.succeeds !== undefined ||
      pushed?.roots !== undefined;
    const opened = reads ? await Session.open(ctx) : new Session(undefined);
    const session = opened.read;
    const call = new Call(opened.served(ctx), opened, request, installation);
    const principal = reads ? await call.#principal() : undefined;
    if (pushed === undefined) return { call };
    const record = await call.#record(pushed, principal);
    if (
      record.unrun !== undefined ||
      unplaced(installation.manifest, pushed.functionName, "mutation") !== undefined
    )
      return { call, record };
    const ran = await Call.#nest(
      ctx,
      installation,
      new Transport(new Transport(pushed.functionName).module).run,
      { push, record, ...(session === undefined ? {} : { session }), token: Nest.token() },
    );
    return { call, record, ran };
  }

  /** {@link Hold} */
  static async #nest(
    this: void,
    ctx: Ctx,
    installation: Installation,
    transport: Transport["run"],
    routed: Routed,
  ): Promise<Ran> {
    const carried = { [Transport.FIELD]: routedCrossing.encode(routed) };
    const size = DocumentSize.value([carried]);
    if (size > LIMITS.functionArgumentBytes) {
      const error = inadmissible(
        "limitExceeded",
        Limit.arguments(getFunctionName(transport), size),
      );
      return { kind: "failed", error };
    }
    const { push } = routed;
    try {
      const answer = routedAnswerCrossing.decode(
        await ctx.runMutation(transport, carried, {
          transactionLimits: await new Meter(ctx).residual(
            Meter.file(
              { epoch: push.epoch !== null, answered: push.acked >= 0 },
              installation.loads.context(Meter.module(installation.component.fields.push)),
            ),
          ),
        }),
      );
      return { kind: "answered", answer };
    } catch (error) {
      const parted = decodeValue(Nest.parted(error, routed.token));
      const unfiled = parted === undefined ? undefined : Unfiled.decode(new ConvexError(parted));
      if (unfiled?.kind === "judged") return unfiled;
      if (unfiled?.kind === "thrown") return { kind: "thrown", thrown: unfiled.thrown };
      const limit = await Runs.limit(new Meter(ctx), error);
      if (limit === undefined) return { kind: "failed", error };
      return { kind: "judged", judgment: { kind: "refused", error: Runs.limited(limit) } };
    }
  }

  /** {@link Hold} */
  static async routed(
    ctx: Ctx,
    carried: unknown,
    replaying: ReadonlyMap<string, Replays>,
  ): Promise<PushAnswer> {
    const { push, record, session, token } = routedCrossing.decode(carried);
    const opened = new Session(session);
    const served = opened.served(ctx);
    const target = replaying.get(record.pushed.functionName);
    if (target === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "a push routed a mutation its module lacks");
    const call = new Call(
      served,
      opened,
      { ...push, records: [record.pushed] },
      target.installation,
    );
    if (session !== undefined) await call.#principal();
    return await call.#pass(record, new Runs(served, replaying)).catch(async (error: unknown) => {
      const kind = Unfiled.decode(error)?.kind;
      if ((kind === "judged" || kind === "thrown") && error instanceof ConvexError)
        throw Nest.part(token, error.data);
      const limit = await Runs.limit(new Meter(served), error);
      if (limit === undefined) throw error;
      throw Nest.part(token, Runs.past(limit).data);
    });
  }

  /** {@link SessionLaw} */
  async #principal(): Promise<Principal | undefined> {
    if (this.#caller.kind === "read") return this.#caller.principal;
    const principal = await Principal.open(this.ctx);
    this.#caller = { kind: "read", principal };
    return principal;
  }

  /** {@link SessionLaw} */
  async #bound(): Promise<CrossingArgs["caller"]> {
    const token = await this.ctx.auth.getUserIdentity();
    const session = token === null ? undefined : Session.decode(token);
    if (this.#caller.kind === "unread" && session !== undefined) return { kind: "unread", session };
    const principal = await this.#principal();
    return {
      kind: "read",
      ...(principal === undefined ? {} : { identity: principal.key }),
      ...(session === undefined ? {} : { session }),
    };
  }

  /** {@link Hold} */
  async #crossing(): Promise<CrossingArgs> {
    const { request } = this;
    const caller = await this.#bound();
    if (request.held !== undefined) {
      const writer = ReplicaName.held(request.replicaId).writer.bytes.slice().buffer;
      if (request.held.writer !== Hex.encode(new Uint8Array(writer)))
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", "a push's held writer is not its replica's");
      Call.#members(request.held.members);
    }
    const { kind: _kind, records: _records, held: _held, ...rest } = request;
    return {
      ...rest,
      caller,
      ...(request.held === undefined ? {} : { held: request.held }),
      records: [],
      places: Paged.encode([]),
      rows: Paged.encode([]),
      ...(this.installation.kinds.size > 0 ? { caps: true as const } : {}),
    };
  }

  /** {@link Hold}, {@link ResentLaw} */
  async #file(record?: Crossable, run?: Run): Promise<PushAnswer> {
    // docs/spec/mutations/admission.yaml, Session
    await this.#principal();
    // docs/spec/fields/log.yaml, Prepared
    const pushes = run?.kind === "thrown" ? this.request.records : [];
    const handed = await this.#imaged(await this.#crossing(), pushes);
    const crossed = await this.#cross({
      ...this.#take(handed, pushes).args,
      records: record === undefined ? [] : [run === undefined ? record : { ...record, run }],
    });
    await this.#enter(crossed.final);
    return await this.#answers(crossed);
  }

  async #cross(crossing: CrossingArgs): Promise<CrossAnswer> {
    Call.#budgeted(crossing);
    const crossed: CrossReply = await this.#guarded.runMutation(
      this.installation.component.fields.push,
      { request: crossing },
    );
    if ("embeddedUnfiled" in crossed) {
      const unfiled = Unfiled.decode(crossed);
      if (unfiled === undefined)
        throw hostedError("EMBEDDED_INVARIANT", "a crossing answered no verdict it is known by");
      throw Unfiled.encode(unfiled);
    }
    if (!("final" in crossed))
      throw hostedError("EMBEDDED_INVARIANT", "a batch's crossing answered a forwarded call's");
    return crossed;
  }

  /** {@link Hold}, {@link RefusedLaw} */
  async #pass(record: Crossable, runs: Runs): Promise<PushAnswer> {
    const { pushed } = record;
    const asked = await this.#crossing();
    let imaged: Promise<Handed> | undefined;
    const image = async () => await (imaged ??= this.#imaged(asked, [pushed]));
    const fielded = this.#framings(this.#fields(pushed));
    const stepped = await this.#step(asked, image, record, runs);
    const handed = this.#take(await image(), [pushed]);
    if (
      stepped.kind === "thrown" &&
      (stepped.wrote || stepped.thrown.error.code === "EMBEDDED_INADMISSIBLE")
    )
      throw Unfiled.encode(stepped);
    const run: Run =
      stepped.kind === "thrown"
        ? { kind: "thrown", thrown: stepped.thrown }
        : await this.#submitted(fielded, stepped.ran, stepped.wrote);
    const size = handed.bytes + DocumentSize.value([{ ...record, run }]);
    if (size > LIMITS.functionArgumentBytes)
      throw Unfiled.encode({
        kind: "judged",
        judgment: {
          kind: "refused",
          error: Runs.limited(Limit.arguments(pushed.functionName, size)),
        },
      });
    const crossed = await this.#cross({ ...handed.args, records: [{ ...record, run }] });
    await this.#enter(
      crossed.final,
      stepped.kind === "ran" && crossed.final.filed > 0 ? stepped.ran : undefined,
    );
    return await this.#answers(crossed);
  }

  /** {@link Hold}, {@link ResentLaw} */
  async #step(
    crossing: CrossingArgs,
    image: () => Promise<Handed>,
    record: Crossable,
    runs: Runs,
  ): Promise<Exclude<Handled, { kind: "prepare" }>> {
    const { pushed } = record;
    if (pushed.prepared !== true) {
      const first = await runs.run(Runs.step(crossing, pushed), this.#snapped);
      if (first.kind !== "prepare") return first;
    }
    let prepared: Step["prepared"];
    try {
      const { args } = this.#take(await image(), [pushed]);
      await this.#cross({ ...args, records: [{ ...record, run: { kind: "prepare" } }] });
    } catch (error) {
      const first = Unfiled.decode(error);
      if (first?.kind !== "prepared") throw error;
      prepared = preparedCrossing.decode(first.step);
    }
    const second = await runs.run(Runs.step(crossing, pushed, prepared), this.#snapped);
    if (second.kind === "prepare")
      throw hostedError("EMBEDDED_INVARIANT", "a prepared record's run asked to be prepared");
    return second;
  }

  /** {@link Hold} */
  async #submitted(
    fielded: Rows<ReadonlyMap<string, true>>,
    stepped: Stepped,
    wrote: boolean,
  ): Promise<Run> {
    const { owed, wrote: _wrote, refiled: _refiled, ...filed } = stepped;
    const owing = await this.#owing(fielded, owed);
    return {
      kind: "ran",
      ran: steppedCrossing.encode({ ...filed, ...(owing.length === 0 ? {} : { owing }) }),
      wrote,
    };
  }

  /** docs/spec/runtime/limits/transactions.yaml, Ranged */
  #framings(places: readonly Omit<Place, "row">[]): Rows<ReadonlyMap<string, true>> {
    const out = new Rows<ReadonlyMap<string, true>>();
    for (const [table, rowId, names] of Call.#fielded(places).rows()) out.set(table, rowId, names);
    return out;
  }

  async #owing(
    fielded: Rows<ReadonlyMap<string, true>>,
    owed: Stepped["owed"],
  ): Promise<NonNullable<Submission["owing"]>> {
    const out: { table: string; rowId: string; bytes: number; versions?: number }[] = [];
    for (const { table, id, set, unset, bytes } of owed) {
      const fields = fielded.get(table, id);
      const row = fields === undefined ? null : await this.#snapped.row(table, id);
      if (fields === undefined || row === null) {
        out.push({ table, rowId: id, bytes });
        continue;
      }
      const due: GenericDocument = { ...row };
      for (const name of unset) delete due[name];
      for (const [name, value] of Object.entries(set)) if (value !== undefined) due[name] = value;
      const { base, versions } = Folds.framed(due, fields.keys());
      out.push({ table, rowId: id, bytes: base, versions });
    }
    return Paged.encode(out);
  }

  /** {@link RefusedLaw}, {@link Untyped} */
  async #record(pushed: Pushed, principal: Principal | undefined): Promise<Crossable> {
    const { ctx, installation } = this;
    let error = Call.#unrun(pushed, this.#lineages.stray(pushed.fields));
    if (error === undefined)
      try {
        ensureReplicated(installation.manifest, pushed.functionName, "mutation");
      } catch (thrown) {
        error = await Runs.refusal(ctx, thrown, undefined);
      }
    if (error === undefined) {
      return { pushed: await this.#named(pushed), ...(await this.#borne(pushed, principal)) };
    }
    const gone = await this.#gone(
      (pushed.failed?.gone ?? []).filter(({ table }) => installation.kinds.has(table)),
    );
    return { pushed, unrun: { error, gone } };
  }

  /** {@link Borne} */
  async #borne(
    pushed: Pushed,
    principal: Principal | undefined,
  ): Promise<Pick<Crossable, "resent" | "stood">> {
    const { ctx, installation, request } = this;
    if (pushed.roots === undefined || request.carried === true || principal === undefined)
      return {};
    const lineages = this.#lineages;
    const minted = Inserts.decode(pushed.inserts);
    await lineages.find(
      [
        ...minted.map(({ localId }) => localId),
        ...pushed.roots.flatMap(({ entries: [first] }) => {
          const op =
            first === undefined ? undefined : readEntry(new Reader(new Uint8Array(first))).body.op;
          return op?.op === "root" && op.name.kind === "row" ? [op.name.row] : [];
        }),
      ],
      "",
    );
    const stood = await new Roots(ctx.db).stood(
      installation,
      {
        id: (table, row) => ctx.db.normalizeId(table, lineages.spelled(row) ?? row),
        get: async (_table, id) => await ctx.db.get(id),
      },
      principal.name,
      {
        calls: pushed.roots,
        inserted: minted.map(({ table, localId }) => ({
          table,
          id: lineages.spelled(localId) ?? localId,
        })),
      },
    );
    return { resent: pushed.roots.map((call) => ({ principal: principal.name, ...call })), stood };
  }

  /** {@link FieldRef}, {@link Aliased}, {@link Shared} */
  async #named(pushed: Pushed): Promise<Pushed> {
    const lineages = this.#lineages;
    const sent = pushed.held;
    for (const { table, rowId, name, field } of sent ?? [])
      if (Lineage.ref(table, rowId, name) !== field)
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", `field ${field} is not ${table}.${name}`);
    const fields = await lineages.bindFields(pushed.fields);
    if (sent === undefined) return { ...pushed, fields };
    const held = (await lineages.bindFields(sent)).map((entry, at) =>
      entry.rowId === sent[at]?.rowId
        ? entry
        : { ...entry, field: Lineage.ref(entry.table, entry.rowId, entry.name) },
    );
    return { ...pushed, fields, held };
  }

  /** {@link Hold} */
  #fields({ held }: Pushed): Omit<Place, "row">[] {
    return (held ?? []).flatMap(({ field, table, rowId, name }) => {
      const kind = this.installation.kinds.get(table)?.get(name);
      return HeldKind.decode(kind) === undefined || kind === undefined
        ? []
        : [{ field, table, rowId, name, kind }];
    });
  }

  /** {@link Hold} */
  #places(pushes: readonly Pushed[]): Place[] {
    const places = new Map(
      pushes.flatMap((pushed) => this.#fields(pushed)).map((place) => [place.field, place]),
    );
    const framed = this.#framed([...places.values()]);
    return [...places.values()].map((place) => ({ ...place, row: this.#row(place, framed) }));
  }

  /** {@link Snapshot} */
  async #imaged(crossing: CrossingArgs, pushes: readonly Pushed[]): Promise<Handed> {
    if (pushes.length === 0) return new Handed(crossing);
    await this.#snapped.stand();
    const rows: HandedRow[] = this.#existing(pushes).map(({ table, rowId }) => ({
      table,
      rowId,
      row: this.#snapped.get(table, rowId) ?? null,
    }));
    return new Handed(crossing, this.#places(pushes), rows);
  }

  /** {@link Snapshot} */
  #take(handed: Handed, pushes: readonly Pushed[]): Handed {
    return handed.take(
      pushes.flatMap((pushed) => this.#fields(pushed)),
      this.#existing(pushes),
    );
  }

  /** {@link Snapshot} */
  #existing(pushes: readonly Pushed[]): { table: string; rowId: string }[] {
    return this.#unborn(pushes.flatMap(({ fields, held }) => [...fields, ...(held ?? [])]));
  }

  static #budgeted(this: void, args: CrossingArgs): void {
    const size = DocumentSize.value([{ request: args }]);
    if (size > LIMITS.functionArgumentBytes)
      throw inadmissible("limitExceeded", Limit.arguments(PUSH, size));
  }

  /** {@link Born} */
  #unborn<Row extends { table: string; rowId: string }>(
    rows: readonly Row[],
  ): { table: string; rowId: string }[] {
    return Rows.distinct(rows).flatMap(({ table, rowId }) =>
      this.#inserted.has(table, rowId) ? [] : [{ table, rowId }],
    );
  }

  #row(
    { table, rowId, name, kind }: Omit<Place, "row">,
    framed: Rows<ReturnType<typeof Folds.framed>>,
  ): Place["row"] {
    const row = this.#snapped.get(table, rowId) ?? null;
    const held = HeldKind.decode(kind);
    const value = held === undefined ? null : valueOf(row, name, held);
    const entry = entryOf(row, name);
    const entries = Embedded.decode(row).shown;
    const { base = 0, versions = 0, stored } = framed.get(table, rowId) ?? {};
    const stood = row?.[name] !== undefined;
    const room = row === null ? undefined : this.installation.room(table, rowId, row);
    return {
      value,
      digest: digest(value),
      ...(entry === undefined ? {} : { entry }),
      ...(entries === undefined ? {} : { entries }),
      bytes: row === null ? 0 : DocumentSize.value(row),
      rest: Folds.rest(row, name),
      present: stood,
      ...(typeof room === "string" ? { room } : {}),
      ...(row === null ? { gone: this.#refs(table, rowId) } : {}),
      framed: {
        row: { table, id: rowId },
        base,
        versions,
        stored: stored?.get(name) ?? 0,
        ...(stood ? {} : { absent: true as const }),
      },
    };
  }

  /** {@link Hold} */
  #framed(places: readonly Omit<Place, "row">[]): Rows<ReturnType<typeof Folds.framed>> {
    const out = new Rows<ReturnType<typeof Folds.framed>>();
    for (const [table, rowId, held] of Call.#fielded(places).rows()) {
      const row = this.#snapped.get(table, rowId) ?? null;
      if (row !== null) out.set(table, rowId, Folds.framed(row, held.keys()));
    }
    return out;
  }

  /** {@link Hold} */
  static #fielded(
    this: void,
    fields: readonly { table: string; rowId: string; name: string }[],
  ): Cells {
    const out = new Cells();
    for (const { table, rowId, name } of fields) out.add(table, rowId, name);
    return out;
  }

  /** {@link Prepared}, {@link Versioned}, {@link Seated} */
  async #enter(final: Final, ran?: Stepped): Promise<void> {
    const { db } = this.ctx;
    // {@link Inline}
    const lineages = new Rows<ArrayBuffer>();
    const born = new Rows<GenericDocument>();
    const gone = new Rows<true>();
    const lefts = new Cells<HeldLeft["left"]>();
    const leaving: { table: string; rowId: string; name: string }[] = [];
    const patches = new Rows<{
      patch: Record<string, Value | undefined>;
      versions: Record<string, Value>;
    }>();
    const held = (table: string, rowId: string) => {
      const patch = patches.get(table, rowId) ?? { patch: {}, versions: {} };
      patches.set(table, rowId, patch);
      return patch;
    };
    for (const { table, rowId, pairs } of ran?.refiled ?? []) lineages.set(table, rowId, pairs);
    for (const { table, rowId, row } of ran?.born ?? []) born.set(table, rowId, row);
    for (const { table, rowId } of ran?.held?.gone ?? []) gone.set(table, rowId, true);
    for (const { table, rowId, name, left } of ran?.held?.held ?? [])
      lefts.set(table, rowId, name, left);
    leaving.push(...(ran?.held?.left ?? []));
    for (const { table, id, set, unset } of ran?.owed ?? []) {
      const patch = held(table, id);
      Object.assign(patch.patch, set);
      for (const name of unset) patch.patch[name] = undefined;
    }
    for (const [table, rowId, row] of born.entries()) this.#entered.set(table, rowId, row);
    const left = Call.#fielded(leaving);
    for (const { table, rowId, field, value } of final.rendered)
      held(table, rowId).patch[field] = value;
    const folded = new Cells<Value>();
    for (const { table, rowId, name, value, version, present, kind } of Paged.decode(
      final.entered,
    )) {
      const patch = held(table, rowId);
      patch.versions[name] = version;
      if (value === undefined) continue;
      folded.set(table, rowId, name, value);
      const shown = present || left.has(table, rowId, name);
      if (shown || !equalValues(value, emptyValue(kind) ?? null)) patch.patch[name] = value;
    }
    for (const [table, rowId, name, left] of lefts.entries()) {
      if (left.kind !== "removed" || born.has(table, rowId)) continue;
      const kind = HeldKind.decode(this.installation.kinds.get(table)?.get(name));
      if (kind === undefined) throw hostedError("EMBEDDED_INVARIANT", `${table}.${name} is held`);
      // docs/spec/fields/log.yaml, Removed
      const rendered =
        folded.get(table, rowId, name) ?? (await this.#snapped.row(table, rowId))?.[name];
      if (rendered === undefined || equalValues(rendered, emptyValue(kind) ?? null))
        held(table, rowId).patch[name] = undefined;
    }
    const units = new Rows<Placement[]>();
    for (const placed of final.units) {
      const { table, rowId } = placed;
      held(table, rowId);
      units.group(table, rowId, placed);
    }
    const patched = [...patches.entries()].filter(([table, rowId]) => !gone.has(table, rowId));
    const owed = new Rows<true>();
    for (const { table, id } of ran?.owed ?? []) owed.set(table, id, true);
    const read = this.#unborn(patched.map(([table, rowId]) => ({ table, rowId }))).filter(
      ({ table, rowId }) => !born.has(table, rowId),
    );
    await this.#snapped.read(read.filter(({ table, rowId }) => owed.has(table, rowId)));
    await this.#snapped.written(read.filter(({ table, rowId }) => !owed.has(table, rowId)));
    for (const [table, rowId, { patch, versions }] of patched) {
      const id = db.normalizeId(table, rowId);
      if (id === null) continue;
      const read = this.#snapped.get(table, rowId);
      // docs/spec/fields/log.yaml, Inserted: one past the record's inserts is in no snapshot.
      const row = read ?? born.get(table, rowId) ?? (await db.get(table, id));
      if (row === null) continue;
      // {@link Versioned}
      const written = units.get(table, rowId) ?? [];
      const before = Embedded.decode(
        Object.hasOwn(patch, EMBEDDED) ? { [EMBEDDED]: patch[EMBEDDED] } : row,
      );
      const pairs = lineages.get(table, rowId);
      const held = pairs === undefined ? before : before.filed(before.lineage, Pairs.decode(pairs));
      const embedded =
        Object.keys(versions).length === 0 && written.length === 0
          ? undefined
          : decodeValue(held.with({ ...held.versions, ...versions }).placing(written).value ?? {});
      const patched = { ...patch, ...(embedded === undefined ? {} : { embedded }) };
      await db.patch(table, id, patched).catch(async (error: unknown) => {
        const limit = await Runs.limit(new Meter(this.ctx), limited(error));
        throw limit === undefined
          ? error
          : Unfiled.encode({
              kind: "judged",
              judgment: { kind: "refused", error: Runs.limited(limit) },
            });
      });
      if (read !== undefined && read !== null) continue;
      const entered: GenericDocument = { ...row };
      for (const [name, value] of Object.entries(patched))
        if (value === undefined) delete entered[name];
        else entered[name] = value;
      this.#entered.set(table, rowId, entered);
    }
  }

  /** {@link Hosted} */
  async #answers(crossed: CrossAnswer): Promise<PushAnswer> {
    const { request } = this;
    // docs/spec/mutations/admission.yaml, Session
    if (
      this.#caller.kind === "unread" &&
      (this.session.asked || Call.#tells(crossed)) &&
      (await this.#principal())?.key !== crossed.identity
    )
      throw Unfiled.encode({ kind: "judged", judgment: { kind: "again" } });
    const asked = request.asked ?? [];
    const mints: Map<string, string>[] = [];
    const born: { table: string; rowId: string }[] = [];
    for (const [at, { effects }] of crossed.answers.entries()) {
      const inserts = effects?.inserts ?? "";
      const record = request.records[at - asked.length];
      const minted = new Map<string, string>();
      mints.push(minted);
      if (record === undefined) {
        for (const id of Taken.decode(inserts)) {
          if (id === null) continue;
          const table = this.#kinded(id);
          if (table !== undefined) born.push({ table, rowId: id });
        }
        continue;
      }
      for (const { id, localId, table } of new Inserts(record.inserts).taken(inserts)) {
        minted.set(id, localId);
        if ((this.installation.kinds.get(table)?.size ?? 0) > 0) born.push({ table, rowId: id });
      }
    }
    const grants =
      request.carried === true
        ? []
        : await this.#grants(crossed.caps, crossed.identity, Rows.distinct(born));
    const metrics = await new Meter(this.ctx).metrics();
    const trace: PushAnswer["trace"] = {
      segments: crossed.segments,
      read: metrics.documentsRead.used,
      written: metrics.documentsWritten.used,
      contexts: crossed.contexts,
    };
    const answers = crossed.answers.map(({ counter: _counter, ...answer }, at) => {
      const pushed = request.records[at - asked.length];
      const minted = mints[at] ?? new Map<string, string>();
      const counter = pushed === undefined ? asked[at]?.counter : pushed.counter;
      if (request.carried === true)
        return encodeAnswer(
          { outcome: answer.outcome, readyThrough: answer.readyThrough, rows: [] },
          counter,
        );
      const digested =
        pushed === undefined
          ? answer
          : { ...answer, ...this.#digested(pushed, answer, minted, answer.effects?.inserts ?? "") };
      return encodeAnswer(digested, counter);
    });
    return {
      answers,
      ...(crossed.chunks === undefined || request.carried === true
        ? {}
        : { chunks: crossed.chunks }),
      ...(grants.length === 0 ? {} : { grants: Paged.encode(grants) }),
      ...(crossed.unbound === true ? { unbound: true } : {}),
      trace,
    };
  }

  /** {@link SessionLaw} */
  static #tells(this: void, { answers, chunks }: CrossAnswer): boolean {
    return (
      chunks !== undefined ||
      answers.some(
        ({ error, rows, fields = [], held, bare, reseal = [], effects = {} }) =>
          error !== undefined ||
          rows.length > 0 ||
          fields.length > 0 ||
          held !== undefined ||
          bare !== undefined ||
          reseal.length > 0 ||
          (effects.schedules ?? []).length > 0 ||
          (effects.uploads ?? []).length > 0 ||
          (effects.revisions ?? []).length > 0,
      )
    );
  }

  /** {@link Reasked} */
  async #grants(
    caps: ArrayBuffer | undefined,
    identity: string | undefined,
    born: Iterable<{ table: string; rowId: string }>,
  ): Promise<Granted[]> {
    if (caps === undefined) return [];
    const seal = new Seal(new Uint8Array(caps));
    const upTo = this.ctx.meta.getSnapshotTs();
    const out: Granted[] = [];
    for (const { table, rowId } of born) {
      const fields = this.installation.kinds.get(table);
      if (fields === undefined || fields.size === 0) continue;
      const sealing = seal.row(identity, { table, rowId });
      const id = this.ctx.db.normalizeId(table, rowId);
      const row =
        this.#entered.get(table, rowId) ?? (id === null ? null : await this.ctx.db.get(table, id));
      out.push({
        table,
        rowId,
        caps: [...fields].map(([field, kind]) => ({
          field,
          cap: sealing.field(field, upTo, disclosedOf(row, field, HeldKind.decode(kind))),
          upTo,
        })),
      });
    }
    return out;
  }

  /** {@link Reasked} */
  #kinded(id: string): string | undefined {
    for (const [table, fields] of this.installation.kinds)
      if (fields.size > 0 && this.ctx.db.normalizeId(table, id) !== null) return table;
    return undefined;
  }

  #digested(
    pushed: Pushed,
    answered: Pick<RecordAnswer, "rows" | "same">,
    minted: ReadonlyMap<string, string>,
    effects: string,
  ): Pick<RecordAnswer, "rows" | "same"> {
    if (answered.rows.every((change) => "at" in change)) return answered;
    if (minted.size === 0) return answered;
    const taken = new Map<string, number>();
    for (const { id, ordinal } of new Inserts(pushed.inserts).taken(effects))
      taken.set(id, ordinal);
    const digests = new Digests(pushed.rows, minted, pushed.randomSeed, taken);
    digests.claim([
      ...Same.decode(answered.same ?? []),
      ...answered.rows.flatMap((change) => ("at" in change ? [change.at] : [])),
    ]);
    const rows: RecordAnswer["rows"] = [];
    for (const change of answered.rows) {
      const named =
        "at" in change
          ? change
          : digests.change(
              this.installation,
              change.table,
              change.rowId,
              change.fields ?? null,
              taken.has(change.rowId),
              Pairs.decode(change.refs),
            );
      if (named !== undefined) rows.push(named);
    }
    if (digests.places.length === 0)
      return answered.same === undefined ? { rows } : { rows, same: answered.same };
    return { rows, same: Same.encode([...Same.decode(answered.same ?? []), ...digests.places]) };
  }

  /** {@link Collected} */
  async #gone(fields: readonly { table: string; rowId: string }[]): Promise<Dropped[]> {
    const unwritten = Rows.distinct(fields).filter(
      ({ table, rowId }) => !this.#inserted.has(table, rowId),
    );
    if (unwritten.length === 0) return [];
    const standing = await Settle.stand(this.ctx, unwritten);
    return unwritten
      .filter((_, at) => standing[at] !== true)
      .map(({ table, rowId }) => ({
        table,
        rowId,
        fields: this.#refs(table, rowId),
      }));
  }

  /** {@link Collected} */
  #refs(table: string, rowId: string): string[] {
    const kinds = this.installation.kinds.get(table);
    return [...(kinds?.keys() ?? [])].map((named) => Lineage.ref(table, rowId, named));
  }

  /** {@link RefusedLaw}, {@link Untyped} */
  static #unrun(this: void, pushed: Pushed, stray: string | undefined): Refused | undefined {
    const row =
      stray === undefined
        ? undefined
        : `Embedded field row ${stray} is not an id of its replicated table.`;
    const oversize =
      pushed.oversize === undefined ? undefined : Limit.arguments(PUSH, pushed.oversize);
    const failed = pushed.failed?.error;
    return (
      Call.#refused({ kind: "oversize" }, oversize) ??
      (failed === undefined
        ? undefined
        : Call.#refused(
            {
              kind: "stub",
              refusal: failed.code === "EMBEDDED_REJECTED" ? "rejected" : "limitExceeded",
            },
            failed.reason ?? "",
            failed.data,
          )) ??
      Call.#refused({ kind: "stub", refusal: "rejected" }, row)
    );
  }

  static #refused(
    this: void,
    entry: Exclude<OutcomeEntry, { kind: "pushed" | "asked" }>,
    reason: string | undefined,
    data?: unknown,
  ): Refused | undefined {
    if (reason === undefined) return undefined;
    switch (Outcome.refusal(entry)) {
      case "rejected":
        return {
          code: "EMBEDDED_REJECTED",
          reason: Runs.bounded(reason),
          ...(data === undefined ? {} : { data }),
        };
      case "limitExceeded":
        return Runs.limited(reason);
    }
  }

  static #members(this: void, members: readonly string[]): void {
    if (new Set(members).size !== members.length)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "a push's held members repeat a writer");
    if (members.some((member) => ReplicaWriter.decode(member) === undefined))
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "a push's held member is no replica's writer");
  }
}
