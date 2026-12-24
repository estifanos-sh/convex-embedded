import type { GenericId, Value } from "convex/values";
import {
  type GenericDataModel,
  type GenericDocument,
  type GenericMutationCtx,
  getFunctionName,
} from "convex/server";

import { ReplicaWriter } from "../component/replicawriter";
import { Meter } from "../component/meter";
import { type Entry as OutcomeEntry, Outcome } from "../component/outcome";
import type { Dropped } from "../component/sequenced/collect";
import { Lineage } from "../component/sequenced/lineage";
import type { Refused } from "../component/sequenced/answers";
import type { Unreturned } from "../../../../docs/spec/sync/pages.yaml";
import { digest } from "../component/chunked/version";
import type { Place } from "../component/chunked/heads";
import { Taken } from "../component/sequenced/taken";
import { type WireContractId, wireContractId } from "../contract/wire";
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
  type CrossingArgs,
  encodeAnswer,
  type Final,
  type Granted,
  type HandedRow,
  type Judgment,
  type Push,
  preparedCrossing,
  routedAnswerCrossing,
  type Routed,
  type PushAnswer,
  type Pushed,
  type RecordAnswer,
  type Step,
  type Stepped,
  type Submission,
  routedCrossing,
  steppedCrossing,
} from "./batch";
import { Unfiled } from "../component/unfiled";
import { Digests } from "./digests";
import { Folds } from "./folds";
import { HeldKind } from "./held";
import { Inserts } from "./inserts";
import type { Installation } from "./installation";
import { Lineages } from "./lineage";
import { Paged } from "./paged";
import { Principal } from "./principal";
import { ensureReplicated, unplaced } from "./query";
import { Cells } from "../lib/cells";
import { Rows } from "../lib/rows";
import type { Replays } from "./replays";
import { Runs } from "./runs";
import { Same } from "./same";
import { Session } from "./session";
import { Settle } from "./settle";
import { disclosedOf, entryOf, Settles, valueOf } from "./settles";
import { Transport } from "./transport";
import type {
  Born,
  Collected,
  Hold,
  Prepared,
  Snapshot,
} from "../../../../docs/spec/fields/log.yaml";
import type { Versioned } from "../../../../docs/spec/fields/merge.yaml";
import type { FieldRef, Shared } from "../../../../docs/spec/fields/lineage.yaml";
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
import type { Stale } from "../../../../docs/spec/runtime/meta.yaml";

const PUSH = "embedded:push";
type Ctx = GenericMutationCtx<GenericDataModel>;
type Crossed = NonNullable<CrossingArgs["record"]>;
/** {@link Hold} */
type Filed = { readonly crossed: CrossAnswer; readonly stepped?: Stepped };
/** {@link Hold} */
export type Ran =
  | { readonly kind: "run"; readonly runs: Runs }
  | { readonly kind: "judged"; readonly judgment: Judgment };

/** {@link Run}, {@link Hold}, {@link BatchLaw}, {@link Prepared} */
export class Call {
  readonly #rows = new Rows<GenericDocument | null>();
  /** {@link Born} */
  readonly #inserted = new Rows<true>();
  /** {@link Prepared} */
  readonly #entered = new Rows<GenericDocument>();
  readonly #lineages: Lineages;
  #identity: string | undefined;
  /** {@link Unreturned} */
  #bound: CrossAnswer["bound"] = { kind: "unfiled" };

  constructor(
    private readonly ctx: Ctx,
    private readonly request: Push,
    private readonly installation: Installation,
    private readonly contractId: WireContractId,
  ) {
    this.#lineages = new Lineages(ctx, installation, {
      get: async (table, id) => {
        await this.#read([{ table, rowId: id }]);
        return this.#rows.get(table, id) ?? null;
      },
    });
    for (const { table, localId } of Inserts.decode(request.record?.inserts ?? ""))
      this.#inserted.set(table, localId, true);
  }

  /** {@link Unreturned} */
  get root(): string | undefined {
    return this.#bound.kind === "filed" ? this.#bound.root : undefined;
  }

  /** {@link Hold} */
  static async push(
    ctx: Ctx,
    request: Push,
    installation: Installation,
    contractId: WireContractId,
  ): Promise<Routed> {
    const opened = await Session.open(ctx);
    const session = opened.read;
    const call = new Call(opened.served(ctx), request, installation, contractId);
    const { record: pushed, ...push } = request;
    const record =
      pushed === undefined ? undefined : await call.#record(pushed, await call.#principal());
    if (
      record === undefined ||
      record.unrun !== undefined ||
      unplaced(installation.manifest, record.pushed.functionName, "mutation") !== undefined
    )
      return { answer: await call.run(record), root: call.root };
    const transport = new Transport(new Transport(record.pushed.functionName).module).run;
    const carried = {
      [Transport.FIELD]: routedCrossing.encode({
        push,
        contractId,
        record,
        ...(session === undefined ? {} : { session }),
      }),
    };
    const size = DocumentSize.value([carried]);
    if (size > LIMITS.functionArgumentBytes)
      throw inadmissible("limitExceeded", Limit.arguments(getFunctionName(transport), size));
    try {
      return routedAnswerCrossing.decode(
        await ctx.runMutation(transport, carried, {
          transactionLimits: await new Meter(ctx).residual(
            Meter.file(
              { epoch: request.epoch !== null, answered: request.acked >= 0 },
              installation.loads.context(Meter.module(installation.component.fields.push)),
            ),
          ),
        }),
      );
    } catch (error) {
      const unfiled = Unfiled.decode(error);
      const limit = unfiled === undefined ? await Runs.limit(new Meter(ctx), error) : undefined;
      const judgment: Judgment | undefined =
        unfiled?.kind === "judged"
          ? unfiled.judgment
          : limit === undefined
            ? undefined
            : { kind: "refused", error: Runs.limited(limit) };
      if (judgment === undefined) throw error;
      return { answer: await call.run(record, { kind: "judged", judgment }), root: call.root };
    }
  }

  /** {@link Hold} */
  static async routed(
    ctx: Ctx,
    carried: unknown,
    replaying: ReadonlyMap<string, Replays>,
  ): Promise<Routed> {
    const { push, contractId, record, session } = routedCrossing.decode(carried);
    const served = new Session(session).served(ctx);
    const target = replaying.get(record.pushed.functionName);
    if (target === undefined)
      throw hostedError("EMBEDDED_INVARIANT", `a push routed ${record.pushed.functionName} unrun`);
    const call = new Call(
      served,
      { ...push, record: record.pushed },
      target.installation,
      wireContractId(contractId),
    );
    return {
      answer: await call.run(record, { kind: "run", runs: new Runs(served, replaying) }),
      ...(call.root === undefined ? {} : { root: call.root }),
    };
  }

  async #principal(): Promise<Principal | undefined> {
    const principal = await Principal.open(this.ctx);
    this.#identity = principal?.key;
    return principal;
  }

  /** {@link Hold} */
  async run(record: Crossed | undefined, ran?: Ran): Promise<PushAnswer> {
    const { request } = this;
    await this.#principal();
    if (request.held !== undefined) {
      const writer = ReplicaName.held(request.replicaId).writer.bytes.slice().buffer;
      if (request.held.writer !== Hex.encode(new Uint8Array(writer)))
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", "a push's held writer is not its replica's");
      Call.#members(request.held.members);
    }
    const { kind: _kind, record: _record, held: _held, ...rest } = request;
    const imaged = ran?.kind === "run" ? record : undefined;
    const handed = imaged === undefined ? [] : await this.#handed(imaged);
    const crossing: CrossingArgs = {
      ...rest,
      ...(this.#identity === undefined ? {} : { identity: this.#identity }),
      contractId: this.contractId,
      ...(request.held === undefined ? {} : { held: request.held }),
      ...(record === undefined ? {} : { record }),
      places: Paged.encode(imaged === undefined ? [] : await this.#places(imaged)),
      rows: Paged.encode(handed),
      ...(this.installation.kinds.size > 0 ? { caps: true as const } : {}),
    };
    const sized = Call.#budgeted(crossing);
    const { crossed, stepped }: Filed =
      record === undefined || record.unrun !== undefined
        ? { crossed: await this.#cross(crossing) }
        : await this.#ran(crossing, sized, record, ran);
    this.#bound = crossed.bound;
    await this.#enter(crossed.final, crossed.final.owes ? stepped : undefined, stepped?.refiled);
    return await this.#answers(crossed);
  }

  async #cross(crossing: CrossingArgs): Promise<CrossAnswer> {
    const crossed = await this.ctx.runMutation(this.installation.component.fields.push, {
      request: crossing,
    });
    if (!("final" in crossed))
      throw hostedError("EMBEDDED_INVARIANT", "a batch's crossing answered a forwarded call's");
    return crossed;
  }

  /** {@link Hold}, {@link ResentLaw} */
  async #ran(
    crossing: CrossingArgs,
    sized: number,
    record: Crossed,
    ran: Ran | undefined,
  ): Promise<Filed> {
    switch (ran?.kind) {
      case "run":
        try {
          return await this.#stepped(crossing, sized, record, ran.runs);
        } catch (error) {
          const unfiled = Unfiled.decode(error);
          if (unfiled?.kind !== "thrown") throw error;
          return {
            crossed: await this.#cross({
              ...crossing,
              run: { kind: "thrown", thrown: unfiled.thrown },
            }),
          };
        }
      case "judged":
        return {
          crossed: await this.#cross({
            ...crossing,
            run: { kind: "judged", judgment: ran.judgment },
          }),
        };
      case undefined:
        throw hostedError(
          "EMBEDDED_INVARIANT",
          `a push ran ${record.pushed.functionName} unrouted`,
        );
    }
  }

  /** {@link Hold}, {@link ResentLaw} */
  async #stepped(
    crossing: CrossingArgs,
    sized: number,
    record: Crossed,
    runs: Runs,
  ): Promise<Filed> {
    let prepared: Step["prepared"];
    if (record.pushed.prepared !== true) {
      const first = await runs.run(Runs.step(crossing, undefined));
      if (first.kind === "ran") return await this.#filed(crossing, sized, record, first.ran);
    }
    try {
      return { crossed: await this.#cross({ ...crossing, run: { kind: "prepare" } }) };
    } catch (error) {
      const first = Unfiled.decode(error);
      if (first?.kind !== "prepared") throw error;
      prepared = preparedCrossing.decode(first.step);
    }
    const second = await runs.run(Runs.step(crossing, prepared));
    if (second.kind === "prepare")
      throw hostedError("EMBEDDED_INVARIANT", "a prepared record's run asked to be prepared");
    return await this.#filed(crossing, sized, record, second.ran);
  }

  /** {@link Hold} */
  async #filed(
    crossing: CrossingArgs,
    sized: number,
    { pushed }: Crossed,
    ran: Stepped,
  ): Promise<Filed> {
    const { owed, refiled: _refiled, ...filed } = ran;
    const owing = this.#owing(crossing, owed);
    const run = {
      kind: "ran" as const,
      ran: steppedCrossing.encode({ ...filed, ...(owing.length === 0 ? {} : { owing }) }),
    };
    const filing = { ...crossing, run };
    const size = sized + DocumentSize.value({ run }) - DocumentSize.value({});
    if (size > LIMITS.functionArgumentBytes)
      throw Unfiled.encode({
        kind: "judged",
        judgment: {
          kind: "refused",
          error: Runs.limited(Limit.arguments(pushed.functionName, size)),
        },
      });
    return { crossed: await this.#cross(filing), stepped: ran };
  }

  /** docs/spec/runtime/limits/transactions.yaml, Ranged */
  #owing(crossing: CrossingArgs, owed: Stepped["owed"]): NonNullable<Submission["owing"]> {
    const held = new Rows<ReadonlyMap<string, true>>();
    for (const [table, rowId, names] of Call.#fielded(Paged.decode(crossing.places)).rows())
      held.set(table, rowId, names);
    return Paged.encode(
      owed.map(({ table, id, set, unset, bytes }) => {
        const fields = held.get(table, id);
        const row = this.#rows.get(table, id);
        if (fields === undefined || row === undefined || row === null)
          return { table, rowId: id, bytes };
        const due: GenericDocument = { ...row };
        for (const name of unset) delete due[name];
        for (const [name, value] of Object.entries(set)) if (value !== undefined) due[name] = value;
        const { base, versions } = Folds.framed(due, fields.keys());
        return { table, rowId: id, bytes: base, versions };
      }),
    );
  }

  /** {@link RefusedLaw}, {@link Untyped} */
  async #record(pushed: Pushed, principal: Principal | undefined): Promise<Crossed> {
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
  ): Promise<Pick<Crossed, "resent" | "stood">> {
    const { ctx, installation, request } = this;
    if (pushed.roots === undefined || request.partition !== undefined || principal === undefined)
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

  /** {@link FieldRef}, {@link Shared} */
  async #named(pushed: Pushed): Promise<Pushed> {
    const lineages = this.#lineages;
    const fields = await lineages.bindFields(pushed.fields);
    const sent = pushed.held;
    if (sent === undefined) return { ...pushed, fields };
    const held = (await lineages.bindFields(sent)).map((entry, at) =>
      entry.rowId === sent[at]?.rowId
        ? entry
        : { ...entry, field: Lineage.ref(entry.table, entry.rowId, entry.name) },
    );
    return { ...pushed, fields, held };
  }

  /** {@link Hold} */
  async #places({ pushed }: Crossed): Promise<Place[]> {
    const { installation } = this;
    const places = new Map<string, Omit<Place, "row">>();
    for (const { field, table, rowId, name } of pushed.held ?? []) {
      const kind = installation.kinds.get(table)?.get(name);
      if (HeldKind.decode(kind) === undefined || kind === undefined) continue;
      places.set(field, { field, table, rowId, name, kind });
    }
    await this.#read([...places.values()]);
    const framed = this.#framed([...places.values()]);
    return [...places.values()].map((place) => ({ ...place, row: this.#row(place, framed) }));
  }

  /** {@link Snapshot} */
  async #handed({ pushed }: Crossed): Promise<HandedRow[]> {
    const named = Rows.distinct(
      [...pushed.fields, ...(pushed.held ?? [])].map(({ table, rowId }) => ({ table, rowId })),
    );
    await this.#read(named);
    const out: HandedRow[] = [];
    for (const { table, rowId } of named) {
      const row = this.#rows.get(table, rowId);
      if (row !== undefined) out.push({ table, rowId, row });
    }
    return out;
  }

  static #budgeted(this: void, args: CrossingArgs): number {
    const size = DocumentSize.value([{ request: args }]);
    if (size > LIMITS.functionArgumentBytes)
      throw inadmissible("limitExceeded", Limit.arguments(PUSH, size));
    return size;
  }

  /** {@link Snapshot}, {@link Stale} */
  async #read(rows: readonly { table: string; rowId: string }[], written = false): Promise<void> {
    const { db, meta } = this.ctx;
    const named: { table: string; rowId: string; id: GenericId<string> }[] = [];
    for (const { table, rowId } of Rows.distinct(rows)) {
      if (this.#rows.has(table, rowId) || this.#inserted.has(table, rowId)) continue;
      const id = db.normalizeId(table, rowId);
      if (id === null) this.#rows.set(table, rowId, null);
      else if (written) this.#rows.set(table, rowId, await db.get(table, id));
      else named.push({ table, rowId, id });
    }
    if (named.length === 0) return;
    const { rows: read, at } = await Settles.read(
      this.ctx,
      named.map(({ table, id }) => ({ table, id })),
    );
    const own = at === meta.getSnapshotTs();
    for (const [n, { table, rowId, id }] of named.entries())
      this.#rows.set(table, rowId, own ? (read[n] ?? null) : await db.get(table, id));
  }

  #row(
    { table, rowId, name, kind }: Omit<Place, "row">,
    framed: Rows<ReturnType<typeof Folds.framed>>,
  ): Place["row"] {
    const row = this.#rows.get(table, rowId) ?? null;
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
      const row = this.#rows.get(table, rowId) ?? null;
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
  async #enter(
    final: Final,
    stepped: Stepped | undefined,
    refiled: Stepped["refiled"],
  ): Promise<void> {
    const { db } = this.ctx;
    // {@link Inline}
    const lineages = new Rows<ArrayBuffer>();
    for (const { table, rowId, pairs } of refiled ?? []) lineages.set(table, rowId, pairs);
    const born = new Rows<GenericDocument>();
    for (const { table, rowId, row } of stepped?.born ?? []) {
      born.set(table, rowId, row);
      this.#entered.set(table, rowId, row);
    }
    const gone = new Rows<true>();
    for (const { table, rowId } of stepped?.held?.gone ?? []) gone.set(table, rowId, true);
    const removed = Call.#fielded(
      (stepped?.held?.held ?? []).filter(({ left }) => left.kind === "removed"),
    );
    const left = Call.#fielded(stepped?.held?.left ?? []);
    const patches = new Rows<{
      patch: Record<string, Value | undefined>;
      versions: Record<string, Value>;
    }>();
    const held = (table: string, rowId: string) => {
      const patch = patches.get(table, rowId) ?? { patch: {}, versions: {} };
      patches.set(table, rowId, patch);
      return patch;
    };
    for (const { table, id, set, unset } of stepped?.owed ?? []) {
      const patch = held(table, id);
      Object.assign(patch.patch, set);
      for (const name of unset) patch.patch[name] = undefined;
    }
    for (const { table, rowId, field, value } of final.rendered)
      held(table, rowId).patch[field] = value;
    for (const { table, rowId, name, value, version, present, kind } of Paged.decode(
      final.entered,
    )) {
      const patch = held(table, rowId);
      patch.versions[name] = version;
      const shown = present || left.has(table, rowId, name);
      if (value !== undefined && (shown || !equalValues(value, emptyValue(kind) ?? null)))
        patch.patch[name] = value;
      else if (value === undefined && removed.has(table, rowId, name)) {
        const before = this.#rows.get(table, rowId);
        if (!born.has(table, rowId) && before !== undefined && before !== null)
          patch.patch[name] = before[name];
      } else if (removed.has(table, rowId, name) && !born.has(table, rowId))
        // docs/spec/fields/log.yaml, Removed
        patch.patch[name] = undefined;
    }
    const units = new Rows<Placement[]>();
    for (const placed of final.units) {
      const { table, rowId } = placed;
      held(table, rowId);
      units.group(table, rowId, placed);
    }
    const patched = [...patches.entries()].filter(([table, rowId]) => !gone.has(table, rowId));
    const owed = new Rows<true>();
    for (const { table, id } of stepped?.owed ?? []) owed.set(table, id, true);
    const read = patched.flatMap(([table, rowId]) =>
      born.has(table, rowId) ? [] : [{ table, rowId }],
    );
    // docs/spec/fields/log.yaml, Inserted; docs/spec/mutations/nested.yaml, Seated
    await this.#read(read.filter(({ table, rowId }) => owed.has(table, rowId)));
    await this.#read(
      read.filter(({ table, rowId }) => !owed.has(table, rowId)),
      true,
    );
    for (const [table, rowId, { patch, versions }] of patched) {
      const id = db.normalizeId(table, rowId);
      if (id === null) continue;
      const read = this.#rows.get(table, rowId);
      const row = read === undefined || read === null ? (born.get(table, rowId) ?? null) : read;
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
    const { record } = request;
    const asked = request.asked ?? [];
    const minted = new Map<string, string>();
    const born: { table: string; rowId: string }[] = [];
    for (const [at, { effects }] of crossed.answers.entries()) {
      const inserts = effects?.inserts ?? "";
      if (at < asked.length || record === undefined) {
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
      request.carried === true ? [] : await this.#grants(crossed.caps, Rows.distinct(born));
    const metrics = await new Meter(this.ctx).metrics();
    const trace: PushAnswer["trace"] = {
      segments: crossed.segments,
      read: metrics.documentsRead.used,
      written: metrics.documentsWritten.used,
      contexts: crossed.contexts,
    };
    const answers = crossed.answers.map(({ counter: _counter, ...answer }, at) => {
      const pushed = at < asked.length ? undefined : record;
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
      ...(crossed.bound.kind === "unbound" ? { unbound: true } : {}),
      trace,
    };
  }

  /** {@link Reasked} */
  async #grants(
    caps: ArrayBuffer | undefined,
    born: Iterable<{ table: string; rowId: string }>,
  ): Promise<Granted[]> {
    if (caps === undefined) return [];
    const seal = new Seal(new Uint8Array(caps));
    const upTo = this.ctx.meta.getSnapshotTs();
    const out: Granted[] = [];
    for (const { table, rowId } of born) {
      const fields = this.installation.kinds.get(table);
      if (fields === undefined || fields.size === 0) continue;
      const sealing = seal.row(this.#identity, { table, rowId });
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
