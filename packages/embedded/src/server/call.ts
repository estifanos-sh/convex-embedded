import type { GenericId, Value } from "convex/values";
import {
  createFunctionHandle,
  type GenericDataModel,
  type GenericDocument,
  type GenericMutationCtx,
} from "convex/server";

import { ReplicaWriter } from "../component/replicawriter";
import { Meter } from "../component/meter";
import { type Entry as OutcomeEntry, Outcome } from "../component/outcome";
import type { Dropped } from "../component/sequenced/collect";
import { Lineage } from "../component/sequenced/lineage";
import type { Refused } from "../component/sequenced/answers";
import { digest } from "../component/chunked/version";
import type { Place } from "../component/chunked/heads";
import { Taken } from "../component/sequenced/taken";
import type { WireContractId } from "../contract/wire";
import { Hex } from "../lib/digest";
import { Reader } from "../lib/reader";
import { readEntry } from "../lib/sealed";
import { Seal } from "../lib/seal";
import { hostedError, inadmissible } from "../lib/error";
import { Limit } from "../lib/limit";
import { DocumentSize } from "../lib/size";
import { LIMITS } from "../lib/limits";
import { EMBEDDED, Embedded, type Placement } from "../schema/embedded";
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
  type Push,
  type PushAnswer,
  type Pushed,
  type RecordAnswer,
} from "./batch";
import { Digests } from "./digests";
import { Folds } from "./folds";
import { HeldKind } from "./held";
import { Inserts } from "./inserts";
import type { Installation } from "./installation";
import { Lineages } from "./lineage";
import { Paged } from "./paged";
import { Principal } from "./principal";
import { ensureReplicated } from "./query";
import { Runs } from "./runs";
import { Same } from "./same";
import { Settle } from "./settle";
import { disclosedOf, entryOf, Settles, valueOf } from "./settles";
import { AudienceReads } from "./audiences";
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
  Untyped,
} from "../../../../docs/spec/sync/push.yaml";
import type { Hosted } from "../../../../docs/spec/sync/status.yaml";
import type { Seated } from "../../../../docs/spec/mutations/nested.yaml";
import type { Borne } from "../../../../docs/spec/sync/keys.yaml";
import type { Stale } from "../../../../docs/spec/runtime/meta.yaml";

const PUSH = "embedded:push";
type Ctx = GenericMutationCtx<GenericDataModel>;
type Crossed = NonNullable<CrossingArgs["record"]>;

/** {@link Run}, {@link Hold}, {@link BatchLaw}, {@link Prepared} */
export class Call {
  readonly #rows = new Map<string, GenericDocument | null>();
  /** {@link Born} */
  readonly #inserted = new Set<string>();
  /** {@link Prepared} */
  readonly #entered = new Map<string, GenericDocument>();
  readonly #lineages: Lineages;
  #identity: string | undefined;

  constructor(
    private readonly ctx: Ctx,
    private readonly request: Push,
    private readonly installation: Installation,
    private readonly contractId: WireContractId,
  ) {
    this.#lineages = new Lineages(ctx, installation, {
      get: async (table, id) => {
        await this.#read([{ table, rowId: id }]);
        return this.#rows.get(Call.#key({ table, rowId: id })) ?? null;
      },
    });
    for (const { table, localId } of Inserts.decode(request.record?.inserts ?? ""))
      this.#inserted.add(Call.#key({ table, rowId: localId }));
  }

  async run(): Promise<PushAnswer> {
    const { ctx, request } = this;
    this.#identity = (await Principal.open(ctx))?.key;
    if (request.held !== undefined) {
      const writer = ReplicaName.held(request.replicaId).writer.bytes.slice().buffer;
      if (request.held.writer !== Hex.encode(new Uint8Array(writer)))
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", "a push's held writer is not its replica's");
      Call.#members(request.held.members);
    }
    const { kind: _kind, record: pushed, held: _held, ...rest } = request;
    const record = pushed === undefined ? undefined : await this.#record(pushed);
    const step = record === undefined ? undefined : await Call.#step(record);
    const handed = record === undefined ? [] : await this.#handed(record);
    const crossing: CrossingArgs = {
      ...rest,
      ...(this.#identity === undefined ? {} : { identity: this.#identity }),
      contractId: this.contractId,
      ...(request.held === undefined ? {} : { held: request.held }),
      ...(record === undefined ? {} : { record }),
      ...(step === undefined ? {} : { step }),
      places: Paged.encode(record === undefined ? [] : await this.#places(record)),
      rows: Paged.encode(handed),
      audiences: await this.#audiences(handed, record === undefined ? [] : [record]),
      ...(this.installation.kinds.size > 0 ? { caps: true as const } : {}),
    };
    const crossed = await ctx.runMutation(this.installation.component.fields.push, {
      request: Call.#budgeted(crossing),
    });
    if (!("final" in crossed))
      throw hostedError("EMBEDDED_INVARIANT", "a batch's crossing answered a forwarded call's");
    await this.#enter(crossed.final);
    await new Settles(ctx.scheduler).rows(Paged.decode(crossed.final.woken));
    return await this.#answers(crossed);
  }

  /** {@link RefusedLaw}, {@link Untyped} */
  async #record(pushed: Pushed): Promise<Crossed> {
    const { ctx, installation } = this;
    let error = Call.#unrun(pushed, this.#lineages.stray(pushed.fields));
    if (error === undefined)
      try {
        ensureReplicated(installation.manifest, pushed.functionName, "mutation");
      } catch (thrown) {
        error = await Runs.refusal(ctx, thrown, undefined);
      }
    if (error === undefined) {
      return { pushed: await this.#named(pushed), ...(await this.#borne(pushed)) };
    }
    const gone = await this.#gone(
      (pushed.failed?.gone ?? []).filter(({ table }) => installation.kinds.has(table)),
    );
    return { pushed, unrun: { error, gone } };
  }

  /** {@link Borne} */
  async #borne(pushed: Pushed): Promise<Pick<Crossed, "resent" | "stood">> {
    const { ctx, installation, request } = this;
    if (pushed.roots === undefined || request.partition !== undefined) return {};
    const principal = await Principal.open(ctx);
    if (principal === undefined) return {};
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

  static async #step(this: void, { pushed, unrun }: Crossed): Promise<string | undefined> {
    if (unrun !== undefined) return undefined;
    const { module } = new Transport(pushed.functionName);
    return await createFunctionHandle(new Transport(module).run);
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
    const named = new Map<string, { table: string; rowId: string }>();
    for (const { table, rowId } of [...pushed.fields, ...(pushed.held ?? [])])
      named.set(Call.#key({ table, rowId }), { table, rowId });
    await this.#read([...named.values()]);
    const out: HandedRow[] = [];
    for (const [key, { table, rowId }] of named) {
      const row = this.#rows.get(key);
      if (row !== undefined) out.push({ table, rowId, row });
    }
    return out;
  }

  /** {@link Rooted} */
  static #budgeted(this: void, args: CrossingArgs): CrossingArgs {
    const reads = new AudienceReads(args.audiences);
    const size = DocumentSize.value([{ request: { ...args, audiences: reads.bare } }]);
    if (size > LIMITS.functionArgumentBytes)
      throw inadmissible("limitExceeded", Limit.arguments(PUSH, size));
    return { ...args, audiences: reads.within(size) };
  }

  /** {@link Rooted} */
  async #audiences(
    rows: readonly HandedRow[],
    records: readonly Crossed[],
  ): Promise<CrossingArgs["audiences"]> {
    const { sealed, placements, manifest } = this.installation;
    const named = new Map<string, CrossingArgs["audiences"][number]>();
    const handed = new Set(rows.map(Call.#key));
    const held = new Set<string>();
    for (const { table, row } of rows)
      for (const field of sealed.get(table) ?? []) {
        const audience: unknown = Reflect.get(Object(row), field.audience);
        if (typeof audience !== "string" || placements.keyed[field.table] === undefined) continue;
        if (this.ctx.db.normalizeId(field.table, audience) === null) continue;
        const lineage = this.#lineages.referenced(row, `/${field.audience}`, audience);
        held.add(`${field.table}\u0000${audience}`);
        named.set(`${field.table}\u0000${lineage}`, { table: field.table, row: lineage });
      }
    for (const { pushed } of records) {
      const [moduleId = "", exportName = "default"] = pushed.functionName.split(":");
      const audiences = manifest?.[moduleId]?.[exportName]?.audiences ?? {};
      for (const [argument, table] of Object.entries(audiences)) {
        const value: unknown = Reflect.get(Object(pushed.args), argument);
        if (typeof value !== "string" || placements.keyed[table] === undefined) continue;
        const id = this.ctx.db.normalizeId(table, value);
        if (id === null || held.has(`${table}\u0000${id}`)) continue;
        const lineage = await this.#lineages.lineage(table, id);
        const key = Call.#key({ table, rowId: id });
        const read = handed.has(key) ? undefined : this.#rows.get(key);
        named.set(`${table}\u0000${lineage}`, {
          table,
          row: lineage,
          ...(read === undefined || read === null ? {} : { read: { rowId: id, row: read } }),
        });
      }
    }
    return [...named.values()];
  }

  /** {@link Snapshot}, {@link Stale} */
  async #read(rows: readonly { table: string; rowId: string }[]): Promise<void> {
    const { db, meta } = this.ctx;
    const unread = new Map<string, { table: string; rowId: string; id: GenericId<string> }>();
    for (const { table, rowId } of rows) {
      const key = Call.#key({ table, rowId });
      if (this.#rows.has(key) || this.#inserted.has(key) || unread.has(key)) continue;
      const id = db.normalizeId(table, rowId);
      if (id === null) this.#rows.set(key, null);
      else unread.set(key, { table, rowId, id });
    }
    if (unread.size === 0) return;
    const named = [...unread.values()];
    const { rows: read, at } = await Settles.read(
      this.ctx,
      named.map(({ table, id }) => ({ table, id })),
    );
    const own = at === meta.getSnapshotTs();
    for (const [n, { table, rowId, id }] of named.entries())
      this.#rows.set(
        Call.#key({ table, rowId }),
        own ? (read[n] ?? null) : await db.get(table, id),
      );
  }

  #row(
    { table, rowId, name, kind }: Omit<Place, "row">,
    framed: ReadonlyMap<string, { base: number; stored: number }>,
  ): Place["row"] {
    const key = Call.#key({ table, rowId });
    const row = this.#rows.get(key) ?? null;
    const held = HeldKind.decode(kind);
    const value = held === undefined ? null : valueOf(row, name, held);
    const entry = entryOf(row, name);
    const entries = Embedded.decode(row).shown;
    const at = framed.get(`${key}\u0000${name}`) ?? { base: 0, stored: 0 };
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
      ...(row === null ? { gone: true as const } : {}),
      framed: {
        row: key,
        base: at.base,
        stored: at.stored,
        ...(stood ? {} : { absent: true as const }),
      },
    };
  }

  /** {@link Hold} */
  #framed(places: readonly Omit<Place, "row">[]): Map<string, { base: number; stored: number }> {
    const names = new Map<string, Set<string>>();
    for (const { table, rowId, name } of places) {
      const key = Call.#key({ table, rowId });
      names.set(key, (names.get(key) ?? new Set()).add(name));
    }
    const out = new Map<string, { base: number; stored: number }>();
    for (const [key, held] of names) {
      const row = this.#rows.get(key) ?? null;
      if (row === null) continue;
      const framed: Record<string, unknown> = { ...row };
      const embedded = Embedded.decode(row);
      const entries: Record<string, unknown> = { ...embedded.versions };
      const stored = new Map<string, number>();
      for (const name of held) {
        const value: unknown = row[name];
        stored.set(name, value === undefined ? 0 : Call.#size(name) + DocumentSize.value(value));
        delete framed[name];
        delete entries[name];
      }
      const kept = embedded.with(entries).value;
      const base = DocumentSize.value({
        ...framed,
        ...(kept === undefined ? {} : { embedded: kept }),
      });
      for (const [name, bytes] of stored) out.set(`${key}\u0000${name}`, { base, stored: bytes });
    }
    return out;
  }

  static #size(this: void, name: string): number {
    const size = new DocumentSize();
    size.key(name);
    return size.bytes;
  }

  /** {@link Prepared}, {@link Versioned}, {@link Seated} */
  async #enter(final: Final): Promise<void> {
    const { db } = this.ctx;
    const born = new Map(final.born.map((row) => [Call.#key(row), row.row]));
    for (const [key, row] of born) this.#entered.set(key, row);
    const gone = new Set(final.gone.map(Call.#key));
    const removed = new Set(final.removed);
    const left = new Set(final.left.map((each) => `${Call.#key(each)}\u0000${each.name}`));
    const patches = new Map<
      string,
      {
        table: string;
        rowId: string;
        patch: Record<string, Value | undefined>;
        versions: Record<string, Value>;
      }
    >();
    const held = (table: string, rowId: string) => {
      const key = Call.#key({ table, rowId });
      const patch = patches.get(key) ?? { table, rowId, patch: {}, versions: {} };
      patches.set(key, patch);
      return patch;
    };
    for (const { table, id, set, unset } of final.owed) {
      const patch = held(table, id);
      Object.assign(patch.patch, set);
      for (const name of unset) patch.patch[name] = undefined;
    }
    for (const { table, rowId, field, value } of final.rendered)
      held(table, rowId).patch[field] = value;
    for (const { table, rowId, name, value, version, present, kind } of Paged.decode(
      final.entered,
    )) {
      const key = Call.#key({ table, rowId });
      const patch = held(table, rowId);
      patch.versions[name] = version;
      const shown = present || left.has(`${key}\u0000${name}`);
      if (value !== undefined && (shown || !equalValues(value, emptyValue(kind) ?? null)))
        patch.patch[name] = value;
      else if (value === undefined && removed.has(`${key}\u0000${name}`)) {
        const before = this.#rows.get(key);
        if (!born.has(key) && before !== undefined && before !== null)
          patch.patch[name] = before[name];
      }
    }
    const units = new Map<string, Placement[]>();
    for (const placed of final.units) {
      const key = Call.#key(placed);
      held(placed.table, placed.rowId);
      units.set(key, [...(units.get(key) ?? []), placed]);
    }
    await this.#read([...patches.entries()].flatMap(([key, row]) => (gone.has(key) ? [] : [row])));
    for (const [key, { table, rowId, patch, versions }] of patches) {
      if (gone.has(key)) continue;
      const id = db.normalizeId(table, rowId);
      if (id === null) continue;
      const read = this.#rows.get(key);
      const row = read === undefined || read === null ? (born.get(key) ?? null) : read;
      if (row === null) continue;
      // {@link Versioned}
      const written = units.get(key) ?? [];
      const held = Embedded.decode(
        Object.hasOwn(patch, EMBEDDED) ? { [EMBEDDED]: patch[EMBEDDED] } : row,
      );
      const embedded =
        Object.keys(versions).length === 0 && written.length === 0
          ? undefined
          : decodeValue(held.with({ ...held.versions, ...versions }).placing(written).value ?? {});
      const patched = { ...patch, ...(embedded === undefined ? {} : { embedded }) };
      await db.patch(table, id, patched);
      if (read !== undefined && read !== null) continue;
      const entered: GenericDocument = { ...row };
      for (const [name, value] of Object.entries(patched))
        if (value === undefined) delete entered[name];
        else entered[name] = value;
      this.#entered.set(key, entered);
    }
  }

  /** {@link Hosted} */
  async #answers(crossed: CrossAnswer): Promise<PushAnswer> {
    const { request } = this;
    const { record } = request;
    const asked = request.asked ?? [];
    const minted = new Map<string, string>();
    const born = new Map<string, { table: string; rowId: string }>();
    for (const [at, { effects }] of crossed.answers.entries()) {
      const inserts = effects?.inserts ?? "";
      if (at < asked.length || record === undefined) {
        for (const id of Taken.decode(inserts)) {
          if (id === null) continue;
          const table = this.#kinded(id);
          if (table !== undefined) born.set(Call.#key({ table, rowId: id }), { table, rowId: id });
        }
        continue;
      }
      for (const { id, localId, table } of new Inserts(record.inserts).taken(inserts)) {
        minted.set(id, localId);
        if ((this.installation.kinds.get(table)?.size ?? 0) > 0)
          born.set(Call.#key({ table, rowId: id }), { table, rowId: id });
      }
    }
    const grants = request.carried === true ? [] : await this.#grants(crossed.caps, born.values());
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
      ...(crossed.unbound === true ? { unbound: true } : {}),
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
        this.#entered.get(Call.#key({ table, rowId })) ??
        (id === null ? null : await this.ctx.db.get(table, id));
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
              change.refs === undefined ? {} : { refs: change.refs },
            );
      if (named !== undefined) rows.push(named);
    }
    if (digests.places.length === 0)
      return answered.same === undefined ? { rows } : { rows, same: answered.same };
    return { rows, same: Same.encode([...Same.decode(answered.same ?? []), ...digests.places]) };
  }

  /** {@link Collected} */
  async #gone(fields: readonly { table: string; rowId: string }[]): Promise<Dropped[]> {
    const { kinds } = this.installation;
    const unwritten = [...new Map(fields.map((row) => [Call.#key(row), row]))].flatMap(
      ([key, row]) => (this.#inserted.has(key) ? [] : [row]),
    );
    if (unwritten.length === 0) return [];
    const standing = await Settle.stand(this.ctx, unwritten);
    return unwritten
      .filter((_, at) => standing[at] !== true)
      .map(({ table, rowId }) => ({
        table,
        rowId,
        fields: [...(kinds.get(table)?.keys() ?? [])].map((named) =>
          Lineage.ref(table, rowId, named),
        ),
      }));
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

  static #key(this: void, { table, rowId }: { table: string; rowId: string }): string {
    return `${table}\u0000${rowId}`;
  }
}
