import { ConvexError, type Infer, v, type Value } from "convex/values";

import { Cells } from "../lib/cells";
import { Denial } from "../lib/denial";
import { Hex } from "../lib/digest";
import { answerable, hostedError, movedRefused, unwound } from "../lib/error";
import { revisionAddress } from "../lib/hash";
import { record as recordOf } from "../lib/record";
import { Rows } from "../lib/rows";
import { landedValidator, type Refusal, removalValidator, statedValidator } from "../lib/write";
import { documentValidator, heldFields, writtenValidator } from "../schema/embedded";
import { emptyValue } from "../sequence/schema";
import { equalValues } from "../sequence/values";
import { Paged, pagedValidator } from "../server/paged";
import type { Deferral } from "../server/audiences";
import type { HeldWrite, Ran } from "../server/ran";
import { claimValidator } from "../server/stored";
import { Transport } from "../server/transport";
import { cellValidator as readValidator } from "../server/watched";
import { Admission } from "./admission";
import { Carrier, type Decision, stoodValidator } from "./carrier";
import { hostedFields, hostedStore } from "./chunked/hosted";
import {
  type Entered,
  enteredValidator,
  FieldWrite,
  fieldWriteValidator,
  type NamedWrite,
} from "./fieldwrite";
import { ensureKind } from "./chunked/kind";
import { DENIED, appendValidator, Keyrings } from "./keyring";
import { Pass } from "./pass";
import { UnitPlacement } from "./placing";
import { ReplicaName } from "./replicaname";
import { Revisions } from "./revision";
import { Room, roomClaimValidator, roomFrameValidator, roomUnitValidator } from "./room";
import { MOVED, Senders } from "./senders";
import { type Bare, unstarted } from "./sequenced/answers";
import type { Admissions } from "./sequenced/admissions";
import {
  type Answered,
  callerValidator,
  effectsValidator,
  epochValidator,
} from "./sequenced/answers";
import { Collect } from "./sequenced/collect";
import { Copies } from "./copies";
import { Rows as Dropped } from "./sequenced/dropped";
import { Insertions } from "./sequenced/insertions";
import { Taken } from "./sequenced/taken";
import type { MutationCtx } from "./server";
import { Stamp } from "./stamp";
import { Told } from "./told";
import { UnitRow } from "./unitrow";
import { Uploads } from "./uploads";
import { Log } from "./chunked/log";
import type { Collected, Hold } from "../../../../docs/spec/fields/log.yaml";
import type { Refused } from "../../../../docs/spec/sync/push.yaml";
import type { Audience } from "../../../../docs/spec/fields/sealed.yaml";
import type { Housed, Superseded, Verified } from "../../../../docs/spec/sync/peers.yaml";
import type { Carried } from "../../../../docs/spec/mutations/admission.yaml";

/** {@link Hold} */
export const pushedValidator = () =>
  v.object({
    standing: statedValidator(),
    caller: callerValidator(),
    epoch: epochValidator(),
    counter: v.number(),
    seed: v.string(),
    clock: v.number(),
    minted: v.number(),

    inserts: v.string(),
    effects: effectsValidator(),
    /** docs/spec/fields/lineage.yaml, Filed */
    filed: v.array(v.string()),
    /** {@link Carried} */
    carried: v.optional(v.literal(true)),
    replayed: v.optional(v.literal(true)),
    /** docs/spec/sync/peers.yaml, Moved */
    moved: v.optional(v.object({ from: v.number(), succeeds: v.string() })),
    retired: v.optional(v.array(v.string())),
    frames: v.optional(v.array(roomFrameValidator())),
    claims: v.optional(v.array(roomClaimValidator())),
    units: v.array(roomUnitValidator()),
    /** {@link Superseded} */
    read: v.array(readValidator()),
    /** {@link Superseded} */
    plain: v.boolean(),
    /** docs/spec/sync/keys.yaml, Borne */
    roots: v.optional(v.array(appendValidator())),
    stood: v.optional(v.array(stoodValidator())),
    sealing: v.optional(v.array(v.string())),
    /** docs/spec/sync/keys.yaml, Invited */
    admits: v.optional(
      v.array(v.object({ principal: v.string(), table: v.string(), row: v.string() })),
    ),
    /** docs/spec/sync/keys.yaml, Resealed */
    resealed: v.optional(v.array(v.string())),
    /** docs/spec/sync/keys.yaml, Told */
    removals: v.optional(v.array(v.object({ ...removalValidator().fields, table: v.string() }))),
    declined: v.optional(v.literal(true)),
    /** docs/spec/files/storage.yaml, Replayed */
    files: v.array(claimValidator()),
    fields: pagedValidator(fieldWriteValidator()),
    /** docs/spec/mutations/revisions.yaml, Displaced */
    images: v.optional(
      v.object({
        time: v.number(),
        rows: v.array(
          v.object({
            table: v.string(),
            rowId: v.string(),
            lineage: v.string(),
            scope: v.optional(v.string()),
            value: documentValidator(),
          }),
        ),
      }),
    ),
    /** docs/spec/sync/peers.yaml, Folded */
    housed: v.optional(
      v.array(
        v.object({ table: v.string(), rowId: v.string(), room: v.string(), ...heldFields() }),
      ),
    ),
  });
export type PushedRecord = Infer<ReturnType<typeof pushedValidator>>;

export const wroteValidator = () =>
  v.object({
    kind: v.literal("wrote"),
    seat: v.optional(v.string()),
    stamp: v.number(),
    entered: pagedValidator(enteredValidator()),
    landed: pagedValidator(landedValidator()),
    /** {@link Housed} */
    units: v.array(writtenValidator()),
  });
export type Admitted = Infer<ReturnType<typeof wroteValidator>>;

type Written = {
  readonly audiences: Deferral["root"][];
  readonly held: Ran["held"][];
  readonly dropped?: ArrayBuffer | undefined;
  readonly senders?: Ran["senders"] | undefined;
  readonly attached?: Ran["attached"] | undefined;
  readonly principal?: string | undefined;
};

/** {@link Verified} */
interface Framed {
  readonly frames: Awaited<ReturnType<Room["admit"]>>;
  readonly placing: UnitPlacement;
  readonly rooms: Rows<string>;
  /** {@link Inserted} */
  readonly left: boolean;
}

/** {@link Hold} */
export class Push {
  readonly #room: Room;

  constructor(
    private readonly ctx: MutationCtx,
    private readonly record: PushedRecord,
  ) {
    this.#room = new Room(ctx);
  }

  /** {@link Refused} */
  async run(written: Written): Promise<Admitted> {
    try {
      return await this.#run(written);
    } catch (error) {
      const coded = answerable(error);
      const data = coded instanceof ConvexError ? recordOf(coded.data) : undefined;
      if (data?.[Transport.REKEY] === true) throw unwound({ kind: "rekey" });
      /** docs/spec/sync/push.yaml, Refused */
      if (
        data?.code === "EMBEDDED_REJECTED" ||
        data?.code === "EMBEDDED_INADMISSIBLE" ||
        data?.code === "EMBEDDED_INVALID_ARGUMENT"
      )
        return await this.#refuse(coded);
      throw error;
    }
  }

  async #run(written: Written): Promise<Admitted> {
    const { audiences, held, dropped, senders = [], attached = [], principal } = written;
    const { ctx, record } = this;
    const admission = await Admission.open(ctx, record);
    if (admission === undefined) throw unwound({ kind: "unbound" });
    const { admissions, writer } = admission;
    const { counter, seed, clock, minted } = record;
    const moved =
      record.moved === undefined ? undefined : await admission.moved(counter, record.moved);
    await admission.retire(record.retired ?? []);
    const replicas = await admissions.next(
      admission.claimed({
        seed,
        counter,
        clock,
        minted,
        ...(moved === undefined ? {} : { moved }),
        ...(record.replayed === true ? { gap: true as const } : {}),
      }),
    );
    let told = replicas.answer();
    /** {@link Carried} */
    if (told?.outcome === "filed" && record.carried === true) told = replicas.answer("asked");
    if (told !== undefined) throw unwound(Told.decode(this.#told(told)));
    const keyrings = new Keyrings(ctx);
    for (const { table, row, refuse, message } of audiences)
      if (refuse.includes(await keyrings.rooted(table, row)))
        return await this.#refuse(hostedError("EMBEDDED_INVALID_ARGUMENT", message));
    await this.#removed(keyrings);
    const decided = await this.#borne(keyrings);
    await this.#sealed(senders, principal, decided?.rows);
    await this.#files(admission.identity);
    await Uploads.judge(ctx.db, attached);
    const marks = await admissions.marks(writer.hex);
    const inserted = await new Insertions(ctx.db).insert(
      record.inserts,
      record.effects.inserts,
      new Set(record.filed),
      counter,
      admission.root,
      admission.identity,
      { prefix: await admissions.prefix(writer), minted: marks?.minted },
    );
    /** docs/spec/fields/ids.yaml, Prefix */
    if (inserted.kind === "refused") return await this.#refuse(inserted.error);
    if (inserted.through !== undefined) admissions.raise(writer.hex, "minted", inserted.through);
    const framed = await this.#framing(writer.hex, admissions, moved);
    const fields = Paged.decode(record.fields);
    const unnamed = Paged.decode(held);
    const copies = new Copies(unnamed);
    /** docs/spec/fields/merge.yaml, Head */
    const headed = unnamed.some(
      ({ of, before, written }) =>
        of === undefined && (written.kind !== "value" || !equalValues(before.value, written.value)),
    );
    await replicas.settle(headed ? "head" : fields.length > 0 ? "merge" : "none", record.effects);
    const { signer } = this.#room;
    if (signer !== undefined) admissions.settle({ signer });
    await this.#roomed(writer.hex, framed);
    const entered: Entered[] = [];
    const bare: Bare[] = [];
    const deployed = await admissions.deployed(writer.hex);
    const folding = new FieldWrite(
      ctx,
      { writer, counter, seed, principal: admission.identity },
      this.#room,
      deployed,
      new Map(fields.map(({ field, rowId }) => [field, rowId])),
    );
    for (const { table, rowId, units, placed } of record.housed ?? [])
      this.#room.holds(table, rowId, units ?? [], placed);
    const merged = new Rows<Map<string, Value>>();
    const argued = new Rows<Map<string, Value>>();
    const overwritten = new Rows<Map<string, Value>>();
    const again: HeldWrite[] = [];
    for (const sent of Copies.ordered(fields)) {
      const named = copies.named(sent);
      const folded = await folding.write(named);
      if (folded.again !== undefined) again.push(folded.again);
      copies.stood(named, folded.stands);
      if (folded.bare !== undefined) bare.push(folded.bare);
      if (named !== sent) {
        entered.push(Copies.entry(named, named.name, folded.stands, folded.entered?.version));
        continue;
      }
      if (folded.entered !== undefined) entered.push(folded.entered);
      for (const [kept, value] of [
        [merged, folded.merged],
        [argued, folded.argued],
        [overwritten, folded.overwritten],
      ] as const) {
        if (value === undefined) continue;
        const row = kept.get(named.table, named.rowId) ?? new Map<string, Value>();
        kept.set(named.table, named.rowId, row.set(named.name, value));
      }
    }
    if (folding.deployed > deployed)
      await new Log(admissions).mark({ writer: writer.hex, deployed: folding.deployed });
    const copied = copies.hosted();
    const hosted = [...copied, ...again];
    for (const [at, answer] of (await hostedFields(hostedStore(ctx, hosted), hosted)).entries()) {
      const write = hosted[at];
      if (write === undefined) continue;
      if (write.of !== undefined && write.written.kind === "value") {
        const folded = answer === "unchanged" ? undefined : answer.folded;
        const version =
          folded?.kind === "folded" && folded.entered ? folded.version : write.before.entry;
        entered.push(Copies.entry(write, write.field, write.written.value, version));
        continue;
      }
      if (answer === "unchanged") continue;
      /** docs/spec/mutations/revisions.yaml, Displaced */
      if (write.of === undefined && at < copied.length) {
        const overwritten = merged.get(write.table, write.rowId) ?? new Map<string, Value>();
        merged.set(write.table, write.rowId, overwritten.set(write.field, write.before.value));
      }
      const { folded } = answer;
      if (folded.kind !== "folded" || !folded.entered) continue;
      const { table, rowId, field, kind } = write;
      entered.push({
        table,
        rowId,
        name: field,
        kind,
        version: folded.version,
        ...(folded.shown && folded.value !== undefined ? { value: folded.value } : {}),
      });
    }
    await this.#displaced(
      [...fields, ...hosted.map((write) => ({ ...write, name: write.field }))],
      [merged, argued, overwritten],
    );
    /** docs/spec/sync/keys.yaml, Borne */
    if (decided !== undefined)
      for (const call of decided.calls) await keyrings.append(ctx, call, decided);
    for (const { principal: member, table, row } of record.admits ?? [])
      await keyrings.admit(ctx, member, table, row);
    /** docs/spec/mutations/admission.yaml, Resend */
    if (bare.length > 0)
      await (await admissions.receipts(writer.hex)).hold([{ counter, bare: Paged.encode(bare) }]);
    await this.#collected(dropped);
    if (record.carried !== true) admission.stamp();
    await admissions.file();
    await admissions.close();
    const seat = admissions.id;
    return {
      kind: "wrote",
      ...(seat === undefined ? {} : { seat }),
      /** {@link Stamped} */
      stamp: Number(ctx.meta.getSnapshotTs() / 1000n),
      entered: Paged.encode(entered),
      landed: Paged.encode(bare.map(unstarted)),
      units: this.#room.written,
    };
  }

  /** docs/spec/mutations/revisions.yaml, Displaced */
  async #displaced(
    fields: readonly Pick<NamedWrite, "table" | "rowId" | "name" | "kind" | "before" | "written">[],
    kept: readonly Rows<Map<string, Value>>[],
  ): Promise<void> {
    const { images, counter } = this.record;
    const sent = new Rows<NonNullable<PushedRecord["images"]>["rows"][number]>();
    for (const image of images?.rows ?? []) sent.set(image.table, image.rowId, image);
    const written = new Rows<(typeof fields)[number][]>();
    for (const named of fields) {
      const row = written.get(named.table, named.rowId) ?? [];
      row.push(named);
      written.set(named.table, named.rowId, row);
    }
    const revisions = new Revisions(this.ctx);
    for (const [table, rowId, values] of kept.flatMap((each) => [...each.entries()])) {
      const image = sent.get(table, rowId);
      if (images === undefined || image === undefined)
        throw hostedError("EMBEDDED_INVARIANT", `no image of ${table} ${rowId} to keep`);
      const value: Record<string, Value> = { ...image.value };
      for (const { name, kind, before, written: wrote } of written.get(table, rowId) ?? []) {
        const stands =
          wrote === undefined
            ? before.value
            : wrote.kind === "value"
              ? wrote.value
              : (emptyValue(ensureKind(kind)) ?? null);
        const after = values.get(name) ?? stands;
        if (value[name] === undefined && equalValues(after, emptyValue(ensureKind(kind)) ?? null))
          continue;
        value[name] = after;
      }
      await revisions.create({
        table,
        rowId,
        value,
        deleted: false,
        ...(image.scope === undefined ? {} : { scope: image.scope }),
        origin: "replaced",
        revId: revisionAddress({ table, lineage: image.lineage, deleted: false, value }),
        replay: { mutationId: String(counter), createdAt: images.time },
      });
    }
  }

  /** {@link Carried} */
  #told(told: Answered): Answered {
    if (this.record.carried !== true) return told;
    const { outcome, readyThrough, at, error } = told;
    return {
      outcome,
      readyThrough,
      ...(at === undefined ? {} : { at }),
      ...(error === undefined ? {} : { error: Push.#coded(error) }),
    };
  }

  /** {@link Carried} */
  static #coded<Error extends Pick<Refusal, "code" | "refusal">>(
    this: void,
    { code, refusal }: Error,
  ): Pick<Refusal, "code" | "refusal"> {
    return { code, ...(refusal === undefined ? {} : { refusal }) };
  }

  /** {@link Refused} */
  async #refuse(error: unknown): Promise<never> {
    const { requestId } = await this.ctx.meta.getRequestMetadata();
    const denied = Denial.decode(error, requestId);
    throw unwound({
      kind: "refused",
      error: this.record.carried === true ? Push.#coded(denied) : denied,
      readyThrough: this.record.counter - 1,
    });
  }

  /** docs/spec/sync/keys.yaml, Borne */
  async #borne(keyrings: Keyrings): Promise<Extract<Decision, { kind: "rooted" }> | undefined> {
    const { roots, stood = [], sealing = [], effects } = this.record;
    if (roots === undefined) return undefined;
    const decided = await new Carrier(roots, stood).decide(keyrings, effects.inserts, (table) =>
      sealing.includes(table),
    );
    if (decided.kind === "denied") throw hostedError("EMBEDDED_INVALID_ARGUMENT", DENIED);
    return decided;
  }

  /** docs/spec/sync/keys.yaml, Told */
  async #removed(keyrings: Keyrings): Promise<void> {
    const removals: Infer<ReturnType<typeof removalValidator>>[] = [];
    for (const { table, ...removal } of this.record.removals ?? [])
      if (await keyrings.names(table, removal.row, removal.user)) removals.push(removal);
    if (removals.length === 0) return;
    if (this.record.declined === true)
      await this.#refuse(
        hostedError("EMBEDDED_UNHELD", "this device can order no Remove of a removed member"),
      );
    throw unwound({ kind: "rekey", ...(this.record.carried === true ? {} : { removals }) });
  }

  /** {@link Audience}; docs/spec/sync/keys.yaml, Withheld */
  async #sealed(
    handles: Ran["senders"],
    principal: string | undefined,
    rooted: Rows<true> | undefined,
  ): Promise<void> {
    const senders = new Senders(this.ctx);
    /** docs/spec/mutations/admission.yaml, Superseded */
    if (!(await senders.hold(this.record.units))) await this.#refuse(movedRefused(MOVED));
    const decided = await senders.decide({
      handles,
      principal,
      resealed: this.record.resealed ?? [],
      rooted,
    });
    switch (decided?.kind) {
      case undefined:
        return;
      case "refused":
        return await this.#refuse(decided.error);
      case "reseal":
        throw unwound({
          kind: "reseal",
          reseal: Paged.encode(this.record.carried === true ? [] : decided.reseal),
          readyThrough: this.record.counter - 1,
        });
    }
  }

  /** docs/spec/files/storage.yaml, Replayed */
  async #files(identity: string | undefined): Promise<void> {
    const { files, standing } = this.record;
    if (files.length === 0) return;
    await new Stamp(this.ctx.db).ensure();
    const bound = await Uploads.carried(
      this.ctx.db,
      {
        ...(identity === undefined ? {} : { identity }),
        replicaId: ReplicaName.held(standing.replica).id,
      },
      files.map(({ storageId }) => storageId),
    );
    for (const [at, { ordinal, sha256, size }] of files.entries())
      if (bound[at]?.sha256 !== sha256 || bound[at]?.size !== size)
        await this.#refuse(
          hostedError(
            "EMBEDDED_INVALID_ARGUMENT",
            `File ${ordinal} this mutation stored is not one its replica uploaded.`,
          ),
        );
  }

  /** {@link Verified}, {@link Superseded} */
  async #framing(
    writer: string,
    admissions: Admissions,
    moved: PushedRecord["moved"],
  ): Promise<Framed> {
    const { counter, units, plain, frames: sent = [] } = this.record;
    const frames = await this.#room.admit(
      { writer, counter, ...(moved === undefined ? {} : { moved }) },
      sent,
      admissions.signer,
    );
    const rooms = new Rows<string>();
    for (const { table, rowId, room } of units)
      if (room !== undefined) rooms.set(table, rowId, room);
    const placing = new UnitPlacement(writer, counter, frames, sent.length);
    if (frames.length > 0)
      await this.#room.supersede(
        frames,
        units.flatMap(({ table, rowId, unit, cells }) =>
          unit === "" ? cells.map((cell) => ({ table, rowId, cell })) : [],
        ),
        plain,
        { writer, claimed: (await admissions.marks(writer))?.claimed },
      );
    return { frames, placing, rooms, left: frames.length < sent.length };
  }

  /** {@link Housed}, {@link Superseded} */
  async #roomed(writer: string, { placing, rooms, left }: Framed): Promise<void> {
    const room = this.#room;
    const { counter, units: written, frames, claims, read, effects } = this.record;
    const inserted = new Set(Taken.decode(effects.inserts));
    /** {@link Inserted} */
    const reframed = new Set(
      (left ? written : []).flatMap((unit) => (unit.inserted === true ? [unit.rowId] : [])),
    );
    for (const { table, rowId, units, placed } of written)
      room.holds(table, rowId, reframed.has(rowId) ? [] : (units ?? []), placed);
    const units = written.filter(({ rowId, cells }) => cells.length > 0 || reframed.has(rowId));
    if (frames !== undefined || claims !== undefined) {
      const wrote = new Cells();
      for (const { table, rowId, cells } of units)
        for (const cell of cells) wrote.add(table, rowId, cell);
      const seen = new Cells();
      for (const { table, id, cell } of read) seen.add(table, id, cell);
      await room.claim({ writer, counter }, claims ?? [], wrote, seen, inserted);
    }
    const placed = new Rows<ReadonlySet<string>>();
    for (const { table, rowId, room: named, units: held, placed: stood } of written) {
      const plain = held?.find((each) => each.unit === "");
      const at = named === undefined ? "" : Hex.encode(new Uint8Array(UnitRow.room(named)));
      const was = stood === undefined ? "" : Hex.encode(new Uint8Array(stood));
      if (inserted.has(rowId) && !reframed.has(rowId) && plain !== undefined && at === was)
        placed.set(table, rowId, new Set(plain.cells.map(({ cell }) => cell)));
    }
    for (const unit of units)
      if (
        unit.unit !== "" ||
        !unit.cells.every((cell) => placed.get(unit.table, unit.rowId)?.has(cell) === true)
      )
        await room.render(unit, [placing.rendered(rooms.get(unit.table, unit.rowId))], unit.cells);
  }

  /** {@link Collected} */
  async #collected(rows: ArrayBuffer | undefined): Promise<void> {
    if (rows === undefined) return;
    const dropped = Dropped.decode(rows);
    if (dropped === undefined)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "cross: dropped rows are not a list of rows");
    await new Collect(this.ctx).start(new Pass(this.ctx), dropped);
  }
}
