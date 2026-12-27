import type { GenericDataModel, GenericDocument, GenericMutationCtx } from "convex/server";
import { ConvexError, type Value as ConvexValue } from "convex/values";

import { validateJson, worded } from "../client/validate";
import { Value } from "../client/value";
import { Mentions } from "../component/sequenced/mentions";
import { answeredLists } from "../component/sequenced/answers";
import { Overrun } from "../component/overrun";
import { Loaded } from "../component/loaded";
import { Meter } from "../component/meter";
import { ReplicaId } from "../component/replicaid";
import { ReplicaName } from "../component/replicaname";
import type { Entered, NamedWrite } from "../component/fieldwrite";
import type { Admitted, PushedRecord } from "../component/push";
import { Lineage } from "../component/sequenced/lineage";
import { sameVersion } from "../component/chunked/version";
import { Rows as Dropped } from "../component/sequenced/dropped";
import { Taken } from "../component/sequenced/taken";
import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY, wireContractId } from "../contract/wire";
import { Denial } from "../lib/denial";
import { Hex } from "../lib/digest";
import { hostedError, inadmissible, replicaRefused, unmade, unwound } from "../lib/error";
import { Limit, type Usage } from "../lib/limit";
import { DocumentSize } from "../lib/size";
import { record as recordOf } from "../lib/record";
import { Rows } from "../lib/rows";
import type { Refusal, Stated, Write as Sent, WriteRecord, Wrote } from "../lib/write";
import { Embedded } from "../schema/embedded";
import { emptyValue } from "../sequence/schema";
import { ensureKind } from "../component/chunked/kind";
import { Unminted } from "./unminted";
import { HeldKind } from "./held";
import { Inserts, type Matched } from "./inserts";
import { Paged } from "./paged";
import { Principal } from "./principal";
import { Rest } from "./rest";
import { Pushed } from "./pushed";
import type { Deferral } from "./audiences";
import type { HeldWrite, Ran } from "./ran";
import { Roots } from "./roots";
import { GET_SESSION, Session } from "./session";
import { entryOf, shows, valueOf } from "./settles";
import { Swaps } from "./swaps";
import { Tagged } from "./tagged";
import { Opens } from "./opens";
import type { Write } from "./write";
import { Writer } from "./writer";
import type { Hold } from "../../../../docs/spec/fields/log.yaml";
import type { Restart } from "../../../../docs/spec/fields/base.yaml";
import type { Refused } from "../../../../docs/spec/sync/push.yaml";
import type { Borne, Invited } from "../../../../docs/spec/sync/keys.yaml";
import type { Session as SessionLaw } from "../../../../docs/spec/mutations/admission.yaml";
import type { Allocated } from "../../../../docs/spec/mutations/scheduler.yaml";
import type { Patch } from "../../../../docs/spec/mutations/revisions.yaml";
import type { Argued } from "../../../../docs/spec/mutations/replay.yaml";

type Ctx = GenericMutationCtx<GenericDataModel>;
type Matches = Matched["taken"];

/** {@link Hold} */
interface Crossed {
  readonly push: PushedRecord;
  readonly audiences: Deferral["root"][];
  readonly held: HeldWrite[][];
  readonly dropped?: ArrayBuffer;
  readonly senders?: Ran["senders"];
  readonly principal?: string;
}

/** docs/spec/fields/merge.yaml, Versioned */
interface Row {
  readonly values: Map<string, ConvexValue | undefined>;
  readonly versions: Record<string, NonNullable<Entered["version"]>>;
  readonly units: Admitted["units"];
}

/** {@link SessionLaw} */
type Read = ConstructorParameters<typeof Session>[0];

type Housed = NonNullable<PushedRecord["housed"]>[number];
type Image = NonNullable<PushedRecord["images"]>["rows"][number];

/** docs/spec/principles.yaml, Cost */
interface Seen {
  readonly row: GenericDocument;
  readonly rest: Rest;
  readonly room: string | undefined;
  readonly gone: boolean;
}

/** {@link Hold} */
interface Run {
  readonly writer: Writer;
  readonly args: Record<string, unknown>;
  readonly bound: Record<string, unknown>;
  readonly ran: Ran;
  readonly taken: Matches;
}

/** {@link Hold}, {@link Refused} */
export class Replay {
  constructor(
    private readonly mutation: Write,
    private readonly ctx: Ctx,
    private readonly sent: Sent,
  ) {}

  async run(authored: unknown): Promise<Wrote> {
    const { push, epoch } = this.sent;
    wireContractId(this.sent.contract);
    const standing: Stated =
      push.kind === "own"
        ? push.standing
        : {
            kind: "partition",
            partition: push.partition,
            replica: push.replica,
            ...(push.root === undefined ? {} : { root: push.root }),
          };
    const own = push.kind === "own" ? push : undefined;
    Replay.#named(standing, own?.retired ?? []);
    const record: WriteRecord = push.record;
    const writer = Replay.#writer(standing, own?.held?.writer);
    const token = await this.ctx.auth.getUserIdentity();
    const session = token === null ? undefined : Session.decode(token);
    /** docs/spec/mutations/admission.yaml, Session */
    const reads =
      standing.kind === "partition" ||
      (own?.retired ?? []).length > 0 ||
      own?.moved !== undefined ||
      record.roots !== undefined;
    const read: Read =
      reads && session !== undefined
        ? { session, answer: await this.ctx.runQuery(GET_SESSION, { sessionId: session }) }
        : undefined;
    const opened = new Session(read);
    const carried = this.sent.push.kind === "carried";
    const bound = opened.served(this.ctx);
    const served = carried ? Pushed.carried(bound) : bound;
    const pushed = new Pushed(served, {
      seed: record.seed,
      time: record.time,
      counter: record.counter,
      writer,
      inserts: record.inserts ?? "",
      ...(record.frames === undefined ? {} : { frames: record.frames }),
      watches: record.frames !== undefined || record.claims !== undefined,
      checkpoints: record.checkpoints ?? [],
      files: (record.files ?? []).map(({ ordinal, storageId, frame }) => ({
        ordinal,
        frame,
        file: { claimed: storageId },
      })),
      stored: 0,
      ...(carried ? { carried } : {}),
    });
    const principal = async (): Promise<Principal | undefined> => {
      if (token === null) return undefined;
      if (session === undefined) return new Principal(token, undefined);
      const user = Principal.user(await served.runQuery(GET_SESSION, { sessionId: session }));
      return user === undefined ? undefined : new Principal(token, user);
    };
    /** docs/spec/mutations/admission.yaml, Session, Partitioned: whether a write about to be
     * refused is another account's, or a signed-out one's, so nothing is filed against its owner. */
    const unbound = async (): Promise<boolean> => {
      const { bound } = this.mutation.installation.component.writes;
      const asks = [
        ...(session !== undefined && read === undefined ? [GET_SESSION] : []),
        ...(standing.kind === "seat" ? [bound] : []),
      ];
      /** docs/spec/sync/push.yaml, Refused */
      if (asks.length > 0 && !(await this.#affords(asks))) return false;
      const held = await principal();
      if (session !== undefined && held === undefined) return true;
      if (standing.kind === "partition")
        return standing.partition !== (held?.key ?? EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY);
      return !(await this.ctx.runQuery(bound, {
        standing,
        caller: {
          kind: "read",
          ...(held === undefined ? {} : { identity: held.key }),
          ...(session === undefined ? {} : { session }),
        },
      }));
    };
    const run = await this.#ran(served, record, pushed, authored, unbound);
    try {
      const { fields, hosted, housed, images, gone, collected } = await this.#fields(run, record);
      const { ran, taken } = run;
      const members = ran.inserts.some(({ table }) =>
        this.mutation.installation.memberships.has(table),
      );
      const tells =
        opened.asked ||
        members ||
        ran.schedules.length + ran.uploads.length + ran.revisions.length + ran.senders.length > 0 ||
        fields.some(({ born }) => born !== undefined);
      const caller = session !== undefined && !tells ? undefined : { principal: await principal() };
      const identity = caller?.principal?.key;
      const effects = {
        inserts: Taken.encode(taken),
        schedules: ran.schedules.map((id, ordinal) => ({ ordinal, id })),
        uploads: ran.uploads.map((url, ordinal) => ({ ordinal, url })),
        revisions: ran.revisions,
        ...(gone.length === 0 ? {} : { gone }),
      };
      const units = ran.room?.units ?? [];
      const crossed: PushedRecord = {
        standing,
        caller:
          caller === undefined && session !== undefined
            ? { kind: "unread", session }
            : {
                kind: "read",
                ...(identity === undefined ? {} : { identity }),
                ...(session === undefined ? {} : { session }),
              },
        epoch: epoch ?? null,
        counter: record.counter,
        seed: record.seed,
        clock: record.clock,
        minted: record.minted ?? 0,
        inserts: record.inserts ?? "",
        effects,
        filed: [...new Set(taken.map(({ table }) => table))].filter((table) =>
          this.mutation.installation.named.has(table),
        ),
        ...(own === undefined ? { carried: true as const } : {}),
        ...(own?.replayed === true ? { replayed: true as const } : {}),
        ...(own?.moved === undefined ? {} : { moved: own.moved }),
        ...(own?.retired === undefined ? {} : { retired: own.retired }),
        ...(record.frames === undefined ? {} : { frames: record.frames }),
        ...(record.claims === undefined ? {} : { claims: record.claims }),
        units,
        ...(housed.length === 0 ? {} : { housed }),
        ...(images.length === 0 ? {} : { images: { time: record.time, rows: images } }),
        read: ran.room?.read ?? [],
        plain:
          taken.length === 0 &&
          ran.schedules.length === 0 &&
          ran.uploads.length === 0 &&
          (record.files ?? []).length === 0 &&
          fields.length === 0 &&
          !ran.removed,
        ...(record.roots === undefined
          ? {}
          : await this.#roots(run, record.roots, caller?.principal, served)),
        ...(members ? { admits: await this.#admits(run, caller?.principal) } : {}),
        ...(ran.removals.length === 0 ? {} : { removals: await this.#removals(run) }),
        ...(record.declined === true ? { declined: true as const } : {}),
        ...(record.resealed === undefined ? {} : { resealed: record.resealed.map(Hex.encode) }),
        files: ran.files,
        fields: Paged.encode(fields),
      };
      const dropped = [...ran.dropped, ...collected];
      const answered = await this.#cross({
        push: crossed,
        audiences: ran.audiences.map(({ root }) => root),
        held: Paged.encode(hosted),
        ...(dropped.length === 0 ? {} : { dropped: Dropped.encode(dropped) }),
        ...(ran.senders.length === 0 ? {} : { senders: ran.senders }),
        ...(ran.attached.length === 0 ? {} : { attached: ran.attached }),
        ...(caller?.principal === undefined ? {} : { principal: caller.principal.name }),
      });
      await this.#entered(run, answered);
      await run.writer.flushed();
      if (own === undefined) return { readyThrough: record.counter };
      const landed = Paged.decode(answered.landed);
      return {
        ...(taken.length === 0 ? {} : { ids: Paged.encode(Taken.decode(effects.inserts)) }),
        ...answeredLists(effects),
        stamp: answered.stamp,
        ...(answered.seat === undefined ? {} : { seat: answered.seat }),
        ...(landed.length === 0 ? {} : { chunks: answered.landed }),
      };
    } catch (error) {
      return await this.#stopped(record, unbound, error);
    }
  }

  static #named(this: void, standing: Stated, retired: readonly string[]): void {
    if (
      ReplicaName.decode(standing.replica) === undefined ||
      (standing.kind === "partition" &&
        ReplicaId.decode(standing.root ?? standing.replica) === undefined) ||
      retired.some((writer) => ReplicaName.decode(writer) === undefined)
    )
      throw unmade(replicaRefused());
  }

  /** docs/spec/mutations/admission.yaml, Writer */
  static #writer(this: void, { replica }: Stated, held: string | undefined): string {
    const writer = ReplicaName.held(replica).writer.hex;
    if (held !== undefined && held !== writer)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "a push's held writer is not its replica's");
    return writer;
  }

  /** {@link Hold}, {@link Refused} */
  async #ran(
    ctx: Ctx,
    record: WriteRecord,
    pushed: Pushed,
    authored: unknown,
    unbound: () => Promise<boolean>,
  ): Promise<Run> {
    const { declaration, installation } = this.mutation;
    const writer = new Writer(ctx, installation, pushed.recorded);
    try {
      /** {@link Argued} */
      const args = declaration.argued(authored);
      validateJson(args, this.mutation.args, worded.argument, writer);
      const opens = new Opens();
      const value = await new Tagged(record.seed).run(
        async () => (await this.mutation.handle(ctx, writer, args, { opens, pushed })) ?? null,
      );
      await this.#returned(value, writer);
      /** docs/spec/runtime/limits/transactions.yaml, Carried */
      if (writer.oversized !== undefined) throw inadmissible("limitExceeded", writer.oversized);
      /** {@link Restart} */
      if (record.crossed === true) this.mutation.restarted(writer, authored);
      await new Swaps(writer).apply(record.sealed ?? [], opens);
      writer.effects.files.push(...pushed.stored.claims);
      /** {@link Allocated} */
      Replay.#allocated(
        writer.effects.schedules,
        record.schedules,
        "Mutation produced missing, reordered, or unexpected scheduled functions.",
      );
      Replay.#allocated(
        writer.effects.uploads,
        record.uploads,
        "Mutation produced missing, reordered, or unexpected upload URLs.",
      );
      const ran = await writer.settled();
      const { taken } = Inserts.match(new Inserts(record.inserts ?? "").entries(), ran.inserts);
      writer.ids.took(taken);
      const { bound } = await writer.ids.bind({ bound: Value.clone(args) });
      return {
        writer,
        args: recordOf(args) ?? {},
        bound: recordOf(bound) ?? {},
        ran,
        taken,
      };
    } catch (error) {
      const limit = await new Overrun(ctx).refuse(error);
      const rooted = await this.mutation.rooted(ctx, writer);
      return await this.#refused(record, unbound, rooted ?? limit ?? error);
    }
  }

  async #refused(
    record: WriteRecord,
    unbound: () => Promise<boolean>,
    error: unknown,
  ): Promise<never> {
    /** docs/spec/mutations/admission.yaml, Session, Partitioned */
    if (await unbound()) throw unwound({ kind: "unbound" });
    const { requestId } = await this.ctx.meta.getRequestMetadata();
    const denied = Denial.decode(error, requestId);
    /** docs/spec/mutations/settlement.yaml, Oversized */
    const crossed =
      denied.data === undefined
        ? undefined
        : (Limit.held(denied.data, 1, new DocumentSize()) ??
          Value.nested(Value.measure({ data: denied.data }).nesting));
    const { code, refusal, ...told }: Refusal =
      crossed === undefined
        ? denied
        : { code: "EMBEDDED_INADMISSIBLE", refusal: "limitExceeded", reason: crossed };
    throw unwound({
      kind: "refused",
      /** {@link Carried} */
      error: {
        code,
        ...(refusal === undefined ? {} : { refusal }),
        ...(this.sent.push.kind === "carried" ? {} : told),
      },
      readyThrough: record.counter - 1,
    });
  }

  /** {@link Guarded} */
  async #affords(calls: readonly unknown[]): Promise<boolean> {
    const loads = this.mutation.installation.loads;
    const loaded = new Loaded(this.ctx.meta, loads, { kind: "unstarted" });
    let reserve: Partial<Usage> = {};
    for (const call of calls)
      reserve = Meter.plus(reserve, Meter.plus(Meter.READ, await loaded.held(call)));
    const metrics = await this.ctx.meta.getTransactionMetrics();
    const read = ["databaseQueries", "documentsRead", "bytesRead"] as const;
    return Meter.short(metrics, reserve, read) === undefined;
  }

  /** docs/spec/runtime/kernel.yaml, Bounded */
  async #returned(value: unknown, writer: Writer): Promise<void> {
    const crossed = Limit.crossed(value);
    if (crossed !== undefined) {
      const { name } = await this.ctx.meta.getFunctionMetadata();
      throw inadmissible("limitExceeded", Limit.returned(name, crossed));
    }
    const { returns } = this.mutation.declaration;
    if (returns !== undefined) validateJson(value, returns, worded.returned, writer);
  }

  static #allocated(
    this: void,
    made: readonly string[],
    expected: number | undefined,
    message: string,
  ): void {
    if (made.length !== (expected ?? 0)) throw hostedError("EMBEDDED_INVALID_ARGUMENT", message);
  }

  /** {@link Hold}, {@link Patch} */
  async #fields(
    { writer, args, bound, ran, taken }: Run,
    record: WriteRecord,
  ): Promise<{
    fields: NamedWrite[];
    hosted: HeldWrite[];
    housed: Housed[];
    images: Image[];
    gone: NonNullable<PushedRecord["effects"]["gone"]>;
    collected: Ran["dropped"];
  }> {
    const { installation } = this.mutation;
    const sent = Paged.decode(record.held ?? []);
    for (const { table, rowId, name, field } of sent)
      if (Lineage.ref(table, rowId, name) !== field)
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", `field ${field} is not ${table}.${name}`);
    const born = new Rows<string>();
    for (const { table, id, localId } of taken)
      if (localId !== undefined) born.set(table, localId, id);
    const named = (await writer.ids.bindFields(sent)).map((entry, at) => {
      const local = sent[at]?.rowId ?? entry.rowId;
      const inserted = born.get(entry.table, local);
      if (inserted !== undefined) return { ...entry, rowId: inserted, born: true };
      const field =
        entry.rowId === local ? entry.field : Lineage.ref(entry.table, entry.rowId, entry.name);
      return { ...entry, field, born: false };
    });
    const written = new Rows<Map<string, HeldWrite>>();
    for (const write of ran.held) {
      const row = written.get(write.table, write.rowId) ?? new Map<string, HeldWrite>();
      row.set(write.field, write);
      written.set(write.table, write.rowId, row);
    }
    const fields: NamedWrite[] = [];
    /** docs/spec/principles.yaml, Cost */
    const read = new Rows<Seen | null>();
    const housed: Housed[] = [];
    const images = new Rows<Image>();
    const gone = new Rows<true>();
    const collected = new Rows<Ran["dropped"][number]>();
    for (const [at, entry] of named.entries()) {
      const { table, rowId, name } = entry;
      const kind = installation.kinds.get(table)?.get(name);
      const held = HeldKind.decode(kind);
      if (kind === undefined || held === undefined)
        throw hostedError("EMBEDDED_REJECTED", `a held field refused (unheld ${table}.${name})`);
      let seen = read.get(table, rowId);
      if (seen === undefined) {
        const stored = await writer.stored(table, rowId);
        const row = stored ?? writer.removed(table, rowId);
        const room = stored === null ? undefined : this.#roomed(table, rowId, stored);
        if (room !== undefined) housed.push(room);
        seen =
          row === null
            ? null
            : { row, rest: new Rest(row), room: room?.room, gone: stored === null };
        read.set(table, rowId, seen);
      }
      const write = written.get(table, rowId)?.get(name);
      written.get(table, rowId)?.delete(name);
      /** docs/spec/fields/base.yaml, Declared */
      const passed =
        held.kind !== "count" &&
        entry.argument !== undefined &&
        Object.hasOwn(this.mutation.declaration.kinds, entry.argument) &&
        Object.hasOwn(bound, entry.argument)
          ? entry.argument
          : undefined;
      const argument = passed === undefined ? undefined : bound[passed];
      /** docs/spec/mutations/revisions.yaml, Unwritten; docs/spec/fields/log.yaml, Collected */
      if (seen === null) {
        if (entry.born) continue;
        gone.set(table, sent[at]?.rowId ?? rowId, true);
        /** docs/spec/fields/log.yaml, Collected */
        const fields = [...(installation.kinds.get(table)?.keys() ?? [])];
        collected.set(table, rowId, {
          table,
          rowId,
          fields: fields.map((each) => Lineage.ref(table, rowId, each)),
        });
        continue;
      }
      /** docs/spec/mutations/revisions.yaml, Unwritten */
      if (!entry.born && !seen.gone && write === undefined && !writer.touched(rowId)) {
        gone.set(table, sent[at]?.rowId ?? rowId, true);
        continue;
      }
      const { row, room } = seen;
      const entered = entryOf(row, name);
      const before = write?.before ?? {
        value: valueOf(row, name, held),
        ...(entered === undefined ? {} : { entry: entered }),
        ...(row[name] === undefined ? { absent: true as const } : {}),
      };
      /** docs/spec/mutations/revisions.yaml, Displaced */
      if (
        !entry.born &&
        images.get(table, rowId) === undefined &&
        (argument === undefined ||
          entry.pair.control === undefined ||
          !sameVersion(entry.pair.row, entryOf(row, name)) ||
          write?.written.kind !== "value" ||
          !Value.equal(write.written.value, argument) ||
          new Unminted(ensureKind(kind), before.value).written(argument) !== undefined)
      )
        images.set(table, rowId, this.#image(table, rowId, row));
      /** docs/spec/fields/lineage.yaml, Respelled */
      const respelled =
        passed === undefined
          ? []
          : [...new Mentions(args[passed]).minted.keys()].flatMap((minted) => {
              const hosted = writer.ids.spelled(minted);
              return hosted === undefined ? [] : [{ minted, hosted }];
            });
      fields.push({
        field: entry.field,
        table,
        rowId,
        name,
        kind,
        counter: entry.counter,
        rows: entry.rows,
        pair: entry.pair,
        ...(entry.emptied === true ? { emptied: true as const } : {}),
        ...(argument === undefined ? {} : { argument }),
        ...(respelled.length === 0 ? {} : { respelled: Paged.encode(respelled) }),
        before,
        rest: write?.rest ?? seen.rest.of(name),
        ...(write === undefined ? {} : { written: write.written }),
        ...(write?.restored === true ? { restored: true as const } : {}),
        ...(entry.born ? { born: { value: row[name] ?? emptyValue(held) ?? null } } : {}),
        ...(room === undefined ? {} : { room }),
        ...(seen.gone ? { gone: true as const } : {}),
      });
    }
    const hosted: HeldWrite[] = [];
    for (const [table, rowId, row] of written.entries()) {
      const restored = new Map<string, ConvexValue | undefined>();
      for (const write of row.values())
        /** {@link Patch} */
        if (write.restored === true)
          restored.set(write.field, write.before.absent === true ? undefined : write.before.value);
        else hosted.push(write);
      if (restored.size > 0) await writer.entered(table, rowId, restored, {});
      /** docs/spec/mutations/revisions.yaml, Displaced */
      const stored = hosted.some((write) => write.table === table && write.rowId === rowId)
        ? await writer.stored(table, rowId)
        : null;
      if (stored !== null && images.get(table, rowId) === undefined)
        images.set(table, rowId, this.#image(table, rowId, stored));
    }
    await this.#mirrored(writer, fields, hosted);
    return {
      fields,
      hosted,
      housed,
      images: [...images.entries()].map(([, , image]) => image),
      gone: [...gone.entries()].map(([table, rowId]) => ({ table, rowId })),
      collected: [...collected.entries()].map(([, , row]) => row),
    };
  }

  /** docs/spec/fields/merge.yaml, Mirrored */
  async #mirrored(writer: Run["writer"], fields: NamedWrite[], hosted: HeldWrite[]): Promise<void> {
    const sources = [
      ...fields.flatMap(({ table, rowId, name, written, born }) =>
        written === undefined || born !== undefined ? [] : [{ table, rowId, field: name }],
      ),
      ...hosted,
    ];
    const places = <W extends { table: string; rowId: string }>(
      writes: readonly W[],
      named: (write: W) => string,
    ) => {
      const at = new Rows<Map<string, number>>();
      for (const [index, write] of writes.entries()) {
        const row = at.get(write.table, write.rowId) ?? new Map<string, number>();
        at.set(write.table, write.rowId, row.set(named(write), index));
      }
      return at;
    };
    const sentAt = places(fields, ({ name }) => name);
    const runAt = places(hosted, ({ field }) => field);
    for (const { table, rowId, field } of sources) {
      for (const [name, declared] of this.mutation.installation.mergeFields.get(table) ?? []) {
        if (declared.kind !== "text" || declared.of !== field) continue;
        const sent = sentAt.get(table, rowId)?.get(name) ?? -1;
        const run = runAt.get(table, rowId)?.get(name) ?? -1;
        const named = fields[sent];
        const wrote = hosted[run];
        if (named !== undefined) fields[sent] = { ...named, of: field };
        else if (wrote !== undefined) hosted[run] = { ...wrote, of: field };
        else {
          const row = await writer.stored(table, rowId);
          const value: unknown = row?.[name];
          if (row === null || typeof value !== "string") continue;
          const entry = entryOf(row, name);
          runAt.set(table, rowId, (runAt.get(table, rowId) ?? new Map()).set(name, hosted.length));
          hosted.push({
            table,
            rowId,
            field: name,
            kind: "text",
            rest: new Rest(row).of(name),
            before: { value, ...(entry === undefined ? {} : { entry }) },
            written: { kind: "value", value },
            of: field,
          });
        }
      }
    }
  }

  /** docs/spec/mutations/revisions.yaml, Displaced, Scope */
  #image(table: string, rowId: string, row: GenericDocument): Image {
    const value = Object.fromEntries(Object.entries(row).filter(([key]) => !key.startsWith("_")));
    const scope: unknown = value[this.mutation.installation.scopes[table] ?? ""];
    return {
      table,
      rowId,
      lineage: Embedded.decode(row).lineage ?? rowId,
      ...(typeof scope === "string" ? { scope } : {}),
      value,
    };
  }

  /** docs/spec/sync/peers.yaml, Folded */
  #roomed(table: string, rowId: string, row: GenericDocument): Housed | undefined {
    const embedded = Embedded.decode(row);
    const room = this.mutation.installation.room(table, rowId, row, embedded);
    if (typeof room !== "string") return undefined;
    const { units, room: placed } = embedded;
    return {
      table,
      rowId,
      room,
      ...(units.length === 0 ? {} : { units: [...units] }),
      ...(placed === undefined ? {} : { placed }),
    };
  }

  /** {@link Invited} */
  async #admits(
    { writer, ran }: Run,
    principal: Principal | undefined,
  ): Promise<NonNullable<PushedRecord["admits"]>> {
    const { installation } = this.mutation;
    const admits: NonNullable<PushedRecord["admits"]> = [];
    if (principal === undefined) return admits;
    for (const { table, id } of ran.inserts) {
      const readers = installation.memberships.get(table);
      if (readers === undefined) continue;
      const row = await writer.stored(table, id);
      const audience = row?.[readers.audience];
      if (row?.[readers.field] !== principal.name || typeof audience !== "string") continue;
      admits.push({
        principal: principal.name,
        table: readers.table,
        row: await writer.ids.lineage(readers.table, audience),
      });
    }
    return admits;
  }

  /** docs/spec/sync/keys.yaml, Told */
  async #removals({ writer, ran }: Run): Promise<NonNullable<PushedRecord["removals"]>> {
    const removals: NonNullable<PushedRecord["removals"]> = [];
    for (const { members, member, audience, user } of ran.removals) {
      const table = this.mutation.installation.memberships.get(members)?.table;
      if (table === undefined || (await writer.stored(table, audience)) === null) continue;
      const row = await writer.ids.lineage(table, audience);
      removals.push({ members, member, table, row, user });
    }
    return removals;
  }

  /** {@link Borne} */
  async #roots(
    { writer, ran, taken }: Run,
    roots: NonNullable<WriteRecord["roots"]>,
    principal: Principal | undefined,
    ctx: Ctx,
  ): Promise<Pick<PushedRecord, "roots" | "stood" | "sealing">> {
    if (principal === undefined)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "a keyring is read and written signed in");
    const stood = await new Roots(ctx.db).stood(
      this.mutation.installation,
      {
        id: (table, row) => writer.normalizeId(table, writer.ids.spelled(row) ?? row),
        get: async (table, id) => await writer.stored(table, id),
      },
      principal.name,
      { calls: roots, inserted: taken },
    );
    return {
      roots: roots.map((call) => ({ principal: principal.name, ...call })),
      stood,
      sealing: ran.sealing,
    };
  }

  /** {@link Hold} */
  async #cross(args: Crossed): Promise<Admitted> {
    const { installation } = this.mutation;
    const answered = await this.ctx.runMutation(installation.component.writes.cross, args);
    if (answered.kind !== "wrote")
      throw hostedError("EMBEDDED_INVARIANT", `a push crossed to ${answered.kind}`);
    return answered;
  }

  /** docs/spec/sync/push.yaml, Refused */
  async #stopped(
    record: WriteRecord,
    unbound: () => Promise<boolean>,
    error: unknown,
  ): Promise<never> {
    const data = error instanceof ConvexError ? recordOf(error.data) : undefined;
    if (data?.["kind"] !== undefined) throw error;
    const limit =
      data?.["code"] === "EMBEDDED_INADMISSIBLE"
        ? error
        : await new Overrun(this.ctx).refuse(error);
    if (limit === undefined) throw error;
    return await this.#refused(record, unbound, limit);
  }

  /** docs/spec/fields/merge.yaml, Versioned */
  async #entered({ writer }: Run, answered: Admitted): Promise<void> {
    const rows = new Rows<Row>();
    const at = (table: string, rowId: string): Row => {
      const found: Row = rows.get(table, rowId) ?? { values: new Map(), versions: {}, units: [] };
      rows.set(table, rowId, found);
      return found;
    };
    const read = new Rows<GenericDocument | null>();
    for (const { table, rowId, name, kind, value, version } of Paged.decode(answered.entered)) {
      const row = at(table, rowId);
      if (version !== undefined) row.versions[name] = version;
      const held = HeldKind.decode(kind);
      if (value === undefined || held === undefined) continue;
      let current = read.get(table, rowId);
      if (current === undefined)
        read.set(table, rowId, (current = await writer.stored(table, rowId)));
      if (!shows(current, name, held, value)) continue;
      const stored: ConvexValue | undefined = current?.[name];
      if (stored === undefined || !Value.equal(stored, value)) row.values.set(name, value);
    }
    for (const unit of answered.units) at(unit.table, unit.rowId).units.push(unit);
    for (const [table, rowId, { values, versions, units }] of rows.entries())
      await writer.entered(table, rowId, values, versions, units);
  }
}
