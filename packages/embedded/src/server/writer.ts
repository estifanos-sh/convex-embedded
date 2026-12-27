import type {
  GenericDataModel,
  GenericDatabaseWriter,
  GenericDocument,
  GenericMutationCtx,
} from "convex/server";
import type { GenericId, Value as ConvexValue } from "convex/values";

import { Value } from "../client/value";
import { validateJson, worded } from "../client/validate";
import { Field } from "../component/chunked/field";
import type { UnitPlacement } from "../component/placing";
import type { Placement } from "../schema/embedded";
import type { RoomUnit } from "../component/room";
import { digest, type Version } from "../component/chunked/version";
import type { AudienceHandle } from "../component/senders";
import { Lineage } from "../component/sequenced/lineage";
import { Cells } from "../lib/cells";
import { hostedError } from "../lib/error";
import { LIMITS } from "../lib/limits";
import { Minted } from "../lib/minted";
import { record } from "../lib/record";
import { Rows } from "../lib/rows";
import { TableNumber } from "../lib/table";
import { copied, decodeValue } from "../runtime/context/values";
import { ensureReplicatedTable } from "../schema/define";
import { EMBEDDED, Embedded } from "../schema/embedded";
import { Audiences, type Taken } from "./audiences";
import { HeldKind } from "./held";
import type { Installation, Readers } from "./installation";
import { Lineages } from "./lineage";
import type { HeldWrite, Ran, Typed } from "./ran";
import { type Found, Reader } from "./reader";
import { Rest } from "./rest";
import { entryOf, valueOf } from "./settles";
import { type Celled, Units } from "./units";
import { Veiled } from "./veiled";
import { Watched } from "./watched";
import { Writes } from "./writes";
import type { Reserved } from "../../../../docs/spec/runtime/schema.yaml";
import type { Located } from "../../../../docs/spec/runtime/dispatch.yaml";
import type { Gone } from "../../../../docs/spec/sync/keys.yaml";
import type { Departed, Superseded as SupersededLaw } from "../../../../docs/spec/sync/peers.yaml";
import type { Hold } from "../../../../docs/spec/fields/log.yaml";
import type { Audience, Image, Opened, Rooted } from "../../../../docs/spec/fields/sealed.yaml";
import type { Inline } from "../../../../docs/spec/fields/lineage.yaml";
import type { Inserted, Joined } from "../../../../docs/spec/sync/peers.yaml";
import type { Nested } from "../../../../docs/spec/mutations/nested.yaml";
import type { Restore } from "../../../../docs/spec/mutations/revisions.yaml";

type Address<V> =
  | [id: GenericId<string>, value: V]
  | [table: string, id: GenericId<string>, value: V];
type PatchValue<T> = { [P in keyof T]?: undefined extends T[P] ? T[P] | undefined : T[P] };
type Ctx = Pick<GenericMutationCtx<GenericDataModel>, "db" | "runQuery" | "meta">;

/** {@link Hold} */
export interface Recorded {
  readonly inserts?: string | undefined;
  readonly placing?: UnitPlacement | undefined;
  /** {@link Joined} */
  readonly watches: boolean;
}

/** {@link Hold} */
export class Writer extends Reader implements GenericDatabaseWriter<GenericDataModel> {
  readonly #lineages: Lineages;
  readonly audiences: Audiences;
  readonly effects: Pick<Ran, "schedules" | "uploads" | "revisions" | "files" | "removed"> = {
    removed: false,
    schedules: [],
    uploads: [],
    revisions: [],
    files: [],
  };
  readonly #db: GenericDatabaseWriter<GenericDataModel>;
  readonly #units: Units;
  readonly #writes: Writes;
  readonly #watched: Watched | undefined;
  readonly #places: Map<string, number>;
  readonly #born = new Map<string, GenericDocument | undefined>();
  readonly #inserted: Ran["inserts"] = [];
  readonly #held = new Cells<HeldWrite>();
  readonly #cells = new Rows<{ readonly cells: Set<string>; readonly stored: Embedded }>();
  readonly #left = new Rows<GenericDocument | null>();
  /** docs/spec/mutations/revisions.yaml, Unwritten */
  readonly #touched = new Set<string>();
  /** {@link Audience} */
  readonly #envelopes = new Rows<Map<string, { audience: unknown; value: unknown } | undefined>>();
  /** {@link Opened} */
  readonly #cellsWritten = new Cells();
  readonly #moved = new Cells();
  /** docs/spec/fields/base.yaml, Restart; each collaborative value a write named, counts aside */
  readonly #typed: {
    readonly table: string;
    readonly field: string;
    readonly value: ConvexValue;
  }[] = [];
  /** docs/spec/runtime/limits/transactions.yaml, Carried */
  oversized: string | undefined;
  readonly #restoring = new Cells();
  readonly #nested: {
    readonly senders: AudienceHandle[];
    readonly units: RoomUnit[];
    readonly dropped: Ran["dropped"];
    readonly attached: Ran["attached"];
    readonly sealing: Ran["sealing"];
    readonly removals: Ran["removals"];
    readonly typed: Typed[];
  } = {
    senders: [],
    units: [],
    dropped: [],
    attached: [],
    sealing: [],
    removals: [],
    typed: [],
  };
  /** docs/spec/principles.yaml, Cost */
  readonly #removed = new Rows<Ran["dropped"][number]>();
  readonly #pending = new Set<Promise<unknown>>();
  /** docs/spec/fields/log.yaml, Issued; a held row's patch the crossing's version joins */
  #owed:
    | {
        readonly table: string;
        readonly id: GenericId<string>;
        readonly patch: PatchValue<GenericDocument>;
      }
    | undefined;
  readonly #issued: Promise<void>[] = [];
  readonly #queried = new Set<string>();
  #tail: Promise<unknown> = Promise.resolve();

  constructor(
    ctx: Ctx & { readonly db: GenericDatabaseWriter<GenericDataModel> },
    installation: Installation,
    private readonly recorded?: Recorded,
    /** {@link Nested} */
    places?: ReadonlyMap<string, number>,
  ) {
    const watched =
      recorded?.watches === true ? new Watched(recorded.placing?.accounted === true) : undefined;
    super(ctx.db, installation, () => this.#lineages, new Rows<true>(), false, watched);
    this.#db = ctx.db;
    this.#lineages = new Lineages(ctx, installation, {
      get: async (table, id) => await this.#current(table, id),
    });
    if (recorded?.inserts !== undefined) this.#lineages.mint(recorded.inserts);
    this.#places = new Map(places);
    this.#units = new Units(installation);
    this.#writes = new Writes(this, installation);
    this.#watched = watched;
    this.audiences = new Audiences(installation, this.#lineages, ctx.db, ctx, {
      born: (id) => this.#born.has(id),
      written: (id) => this.#born.get(id),
      current: async (table, id) => await this.#current(table, id),
    });
  }

  get vars(): GenericDatabaseWriter<GenericDataModel>["vars"] {
    return this.#db.vars;
  }

  get ids(): Lineages {
    return this.#lineages;
  }

  /** {@link SupersededLaw} */
  get watch(): Watched {
    return this.#watched ?? new Watched();
  }

  /** {@link Opened} */
  get written(): Cells {
    return this.#cellsWritten;
  }

  /** docs/spec/fields/log.yaml, Snapshot */
  async stored(table: string, id: string): Promise<GenericDocument | null> {
    return await this.#current(table, id);
  }

  /** {@link Image} */
  sealed(table: string, id: string, field: string): boolean {
    return this.#envelopes.get(table, id)?.has(field) === true;
  }

  /** {@link Departed} */
  async moved(table: string, id: string, field: string): Promise<boolean> {
    const prior = this.#envelopes.get(table, id)?.get(field);
    const audience = this.installation.sealed.get(table)?.get(field)?.audience;
    const row = await this.#current(table, id);
    return (
      prior !== undefined &&
      audience !== undefined &&
      row !== null &&
      row[audience] !== prior.audience &&
      Value.equal(row[field], prior.value)
    );
  }

  /** docs/spec/runtime/limits/transactions.yaml, Replay */
  async flushed(): Promise<void> {
    await this.#idle();
    await this.#issue();
  }

  /** {@link Restore} */
  restore(table: string, rowId: string): void {
    this.#restoring.add(table, rowId, "");
  }

  /** {@link Restore} */
  async visible(table: string, rowId: string): Promise<GenericDocument | null> {
    const row = await this.#current(table, rowId);
    return row === null ? null : Writer.#bare(row);
  }

  /** docs/spec/mutations/revisions.yaml, Inserted */
  async place(table: string, rowId: string): Promise<number | undefined> {
    return this.#lineages.place(await this.#lineages.lineage(table, rowId));
  }

  /** docs/spec/fields/log.yaml, Issued */
  async entered(
    table: string,
    rowId: string,
    values: ReadonlyMap<string, ConvexValue | undefined>,
    versions: Readonly<Record<string, Version>>,
    units: readonly Placement[] = [],
  ): Promise<void> {
    const id = this.#db.normalizeId(table, rowId);
    const current = id === null ? null : await this.#current(table, id);
    if (id === null || current === null) return;
    const next: GenericDocument = { ...current };
    for (const [field, value] of values)
      if (value === undefined) delete next[field];
      else next[field] = value;
    const stored = Embedded.decode(current);
    const restamped =
      values.size === 0
        ? undefined
        : await this.#lineages.restamped(table, current, next, stored, [...values.keys()]);
    const embedded = restamped ?? stored;
    const stamped = embedded.with({ ...embedded.versions, ...versions });
    const reserved = decodeValue(
      units.length === 0 ? stamped.value : (stamped.placing(units).value ?? {}),
    );
    const owed = this.#owed;
    const joins = owed !== undefined && owed.table === table && owed.id === id;
    if (joins) this.#owed = undefined;
    await this.#db.patch(table, id, {
      ...(joins ? owed.patch : {}),
      ...Object.fromEntries(values),
      [EMBEDDED]: reserved,
    });
    if (reserved === undefined) delete next[EMBEDDED];
    else next[EMBEDDED] = reserved;
    this.#left.set(table, id, next);
  }

  /** {@link Nested} */
  get places(): ReadonlyMap<string, number> {
    return this.#places;
  }

  holds(table: string, id: string): boolean {
    return this.#lineages.takes(table, id);
  }

  override normalizeId<T extends string>(table: T, id: string): GenericId<T> | null {
    return this.#hosted(table) ? this.#db.normalizeId(table, id) : super.normalizeId(table, id);
  }

  /** {@link Located} */
  override async get(
    ...address: [id: GenericId<string>] | [table: string, id: GenericId<string>]
  ): Promise<GenericDocument | null> {
    /** docs/spec/mutations/nested.yaml, Serial */
    void this.#issue();
    if (address.length === 2) {
      const [table, id] = address;
      return this.#hosted(table) ? await this.#db.get(table, id) : await super.get(table, id);
    }
    const [given] = address;
    if (!Writer.#spelled(given)) return await this.#db.get(given);
    const [table, id] = this.#lineages.address(given, this.installation.addressed);
    if (table !== undefined && id !== undefined) return await super.get(table, id);
    return TableNumber.decode(given) === undefined ? null : await this.#db.get(given);
  }

  override query(table: string): ReturnType<Reader["query"]> {
    this.#queried.add(table);
    if (this.#owed?.table === table) void this.#issue();
    return this.#hosted(table) ? this.#db.query(table) : super.query(table);
  }

  override note(
    table: string,
    held: GenericDocument,
    found: Found,
    met?: () => readonly string[],
  ): GenericDocument {
    if (typeof held._id === "string") {
      this.#lineages.learn(table, held._id);
      this.#touch(table, held._id);
    }
    return super.note(table, held, found, met);
  }

  async insert<T extends string>(table: T, handed: GenericDocument): Promise<GenericId<T>> {
    if (handed === undefined || this.#hosted(table))
      return await this.#track(this.#db.insert(table, handed));
    const value = copied(handed, "dropped", "hosted");
    if (this.installation.claims(table, value)) throw this.installation.reservation(table, value);
    ensureReplicatedTable(this.installation.replicated, table);
    if (record(value) === undefined) return await this.#track(this.#db.insert(table, value));
    return await this.#serial(() => this.#insert(table, Writer.#bare(value)));
  }

  async patch(...address: Address<PatchValue<GenericDocument>>): Promise<void> {
    await this.#addressed("patch", address, async (table, id, value, claimed) => {
      if (claimed !== undefined) await this.#refuseReserved(table, id, claimed, true);
      await this.#patch(table, id, value);
    });
  }

  async replace(...address: Address<GenericDocument>): Promise<void> {
    await this.#addressed("replace", address, async (table, id, value, claimed) => {
      if (claimed !== undefined) await this.#refuseReserved(table, id, claimed, false);
      await this.#replace(table, id, value);
    });
  }

  async delete(
    ...address: [id: GenericId<string>] | [table: string, id: GenericId<string>]
  ): Promise<void> {
    const [table, id] = address.length === 2 ? address : this.#located(address[0]);
    if (table === undefined) return await this.#track(this.#db.delete(id));
    if (this.#hosted(table)) return await this.#track(this.#db.delete(table, id));
    await this.#serial(() => this.#delete(table, id));
  }

  /** docs/spec/mutations/revisions.yaml, Displaced */
  async #opened(
    table: string,
    id: string,
    fields: Iterable<string>,
  ): Promise<GenericDocument | null> {
    const current = await this.#current(table, id);
    if (current === null) return null;
    const row: GenericDocument = { ...current };
    for (const field of fields) {
      const held = this.#held.get(table, id, field);
      if (held === undefined) continue;
      if (held.before.absent === true) delete row[field];
      else row[field] = held.before.value;
    }
    return row;
  }

  /** docs/spec/mutations/revisions.yaml, Unwritten */
  #touch(table: string, id: string): void {
    if (this.installation.kinds.get(table) !== undefined) this.#touched.add(id);
  }

  /** docs/spec/mutations/revisions.yaml, Unwritten */
  touched(id: string): boolean {
    return this.#touched.has(id);
  }

  /** docs/spec/mutations/revisions.yaml, Displaced */
  removed(table: string, id: string): GenericDocument | null {
    return this.#removed.get(table, id)?.row ?? null;
  }

  #drop(dropped: Ran["dropped"][number]): void {
    this.#nested.dropped.push(dropped);
    if (!this.#removed.has(dropped.table, dropped.rowId))
      this.#removed.set(dropped.table, dropped.rowId, dropped);
  }

  /** {@link Nested} */
  async absorb(ran: Ran, typed: readonly Typed[]): Promise<void> {
    for (const insert of ran.inserts) {
      const { table, id } = insert;
      const place = this.#places.get(table) ?? 0;
      const lineage = this.#lineages.minted(table, place);
      if (lineage !== undefined) this.#lineages.inserted(table, id, lineage);
      this.#inserted.push(insert);
      this.#born.set(id, undefined);
      this.#places.set(table, place + 1);
    }
    for (const write of ran.held) {
      const { table, rowId, field, written } = write;
      const held = this.#held.get(table, rowId, field);
      if (held !== undefined) this.#held.set(table, rowId, field, { ...held, written });
      else if (!this.#born.has(rowId)) this.#held.set(table, rowId, field, write);
      /** docs/spec/fields/merge.yaml, Assigned: a row this run inserted is stored named. */
      else if (written.kind === "value") {
        const id = this.#db.normalizeId(table, rowId);
        const patch = { [field]: this.#named(table, field, written.value) };
        if (id !== null) await this.#serial(async () => await this.#db.patch(table, id, patch));
      }
    }
    for (const { table, rowId, fields, row } of ran.dropped) {
      this.#drop({ table, rowId, fields, ...(row === undefined ? {} : { row }) });
      this.#forget(table, rowId);
    }
    this.#nested.typed.push(...typed);
    this.audiences.defers(ran.audiences, ran.cancelled);
    this.#nested.senders.push(...ran.senders);
    this.#nested.attached.push(...ran.attached);
    this.audiences.admit(ran.admitted);
    this.#nested.sealing.push(...ran.sealing);
    this.#nested.removals.push(...ran.removals);
    for (const id of ran.touched) this.#touched.add(id);
    this.#nested.units.push(...(ran.room?.units ?? []));
    this.#watched?.add(ran.room?.read ?? []);
    this.effects.schedules.push(...ran.schedules);
    this.effects.uploads.push(...ran.uploads);
    this.effects.revisions.push(...ran.revisions);
    this.effects.files.push(...ran.files);
    this.effects.removed ||= ran.removed;
    this.#left.clear();
  }

  /** docs/spec/fields/base.yaml, Restart */
  typed(): Typed[] {
    return [
      ...this.#nested.typed,
      ...this.#typed.map(({ table, field, value }) => ({ table, field, digest: digest(value) })),
    ];
  }

  /** {@link Hold} */
  async settled(): Promise<Ran> {
    await this.#idle();
    if (this.recorded === undefined && this.#moved.size > 0)
      throw hostedError(
        "EMBEDDED_UNHELD",
        "a membership is inserted, deleted or moved only by a member's device that holds what its run reads, which signs its keyring",
      );
    await this.audiences.rooted();
    const held: HeldWrite[] = [];
    const read = new Rows<{ row: GenericDocument | null; rest: Rest }>();
    for (const [table, rowId, field, write] of this.#held.entries()) {
      let left = read.get(table, rowId);
      if (left === undefined) {
        const row = await this.#current(table, rowId);
        read.set(table, rowId, (left = { row, rest: new Rest(row) }));
      }
      /** docs/spec/fields/sealed.yaml, Rooted */
      if (Veiled.decode(left.row?.[field]) !== undefined) continue;
      held.push({ ...write, rest: left.rest.of(field) });
    }
    const units = await this.#lodged();
    return {
      inserts: this.#inserted,
      ...this.effects,
      held,
      ...this.audiences.cross(),
      dropped: this.#nested.dropped,
      senders: await this.#senders(),
      sealing: await this.#sealing(),
      attached: [...this.#nested.attached, ...(await this.#attached())],
      admitted: this.audiences.admitted,
      removals: this.#nested.removals,
      touched: [...this.#touched],
      ...(units.length === 0 && (this.#watched?.fields.size ?? 0) === 0
        ? {}
        : {
            room: { units, read: Watched.listed(this.#watched?.fields ?? new Cells()) },
          }),
    };
  }

  get #accounted(): boolean {
    return this.recorded?.placing?.accounted === true;
  }

  /** {@link Located} */
  #hosted(table: string): boolean {
    return !this.installation.replicated.has(table) && !this.installation.local.has(table);
  }

  static #spelled(this: void, id: string): boolean {
    return Minted.owner(id) !== undefined || TableNumber.decode(id) !== undefined;
  }

  static #bare(this: void, row: GenericDocument): GenericDocument {
    if (!Object.hasOwn(row, EMBEDDED)) return row;
    const { [EMBEDDED]: _held, ...rest } = row;
    return rest;
  }

  /** {@link Located} */
  #located(id: GenericId<string>): [table: string | undefined, id: GenericId<string>] {
    if (!Writer.#spelled(id)) return [undefined, id];
    const [table, known] = this.#lineages.address(id, this.installation.addressed);
    if (table !== undefined && known !== undefined) return [table, known];
    if (TableNumber.decode(id) !== undefined) return [undefined, id];
    throw hostedError(
      "EMBEDDED_INVALID_ARGUMENT",
      "Unable to resolve the table for an unqualified document ID.",
    );
  }

  async #idle(): Promise<void> {
    await this.#tail;
    await Promise.allSettled(this.#pending);
    await Promise.all(this.#issued);
  }

  /** docs/spec/principles.yaml, Convex; the call is made before this returns, ahead of any read */
  #issue(): Promise<void> {
    const owed = this.#owed;
    if (owed === undefined) return Promise.resolve();
    this.#owed = undefined;
    const written = this.#db.patch(owed.table, owed.id, owed.patch);
    this.#issued.push(written);
    return written;
  }

  async #track<T>(write: Promise<T>): Promise<T> {
    this.#pending.add(write);
    return await write;
  }

  async #serial<T>(write: () => Promise<T>): Promise<T> {
    const run = this.#tail.then(async () => {
      await this.#issue();
      return await write();
    });
    this.#tail = run.catch(() => undefined);
    return await run;
  }

  async #current(table: string, id: string): Promise<GenericDocument | null> {
    const left = this.#left.get(table, id);
    if (left !== undefined) return left;
    const found = this.#db.normalizeId(table, id);
    return found === null ? null : await this.#db.get(table, found);
  }

  /** {@link Located}, {@link Reserved} */
  async #addressed<V extends PatchValue<GenericDocument>>(
    method: "patch" | "replace",
    address: Address<V>,
    replicated: (
      table: string,
      id: GenericId<string>,
      value: V,
      claimed: V | undefined,
    ) => Promise<void>,
  ): Promise<void> {
    const convex = async (...args: unknown[]): Promise<void> => {
      await this.#track(Reflect.apply(Reflect.get(this.#db, method), this.#db, args));
    };
    const [named, id, given] = address.length === 2 ? [undefined, ...address] : address;
    const value =
      given === undefined || !Writer.#spelled(id)
        ? undefined
        : copied(given, method === "patch" ? "kept" : "dropped", "hosted");
    if (value === undefined || record(value) === undefined) return await convex(...address);
    const [table, located] = named === undefined ? this.#located(id) : [named, id];
    if (table === undefined) return await convex(located, value);
    if (this.#hosted(table)) return await convex(table, located, value);
    ensureReplicatedTable(this.installation.replicated, table);
    const claimed = this.installation.claims(table, value) ? { ...value } : undefined;
    delete value[EMBEDDED];
    await this.#serial(() => replicated(table, located, value, claimed));
  }

  /** {@link Reserved} */
  async #refuseReserved(
    table: string,
    id: GenericId<string>,
    claimed: PatchValue<GenericDocument>,
    whole: boolean,
  ): Promise<void> {
    const current = await this.#current(table, id);
    if (current !== null)
      throw this.installation.reservation(table, claimed, whole ? current : undefined);
  }

  /** {@link Inline}, {@link Inserted}, {@link Audience} */
  async #insert<T extends string>(table: T, value: GenericDocument): Promise<GenericId<T>> {
    for (const [field, { optional }] of this.installation.mergeFields.get(table) ?? []) {
      const held = value[field];
      this.#writes.present(table, field, held, optional === true);
      if (held !== undefined && !this.#writes.veils(value, null, field)) {
        this.#writes.check(table, field, held);
        value[field] = this.#named(table, field, held);
      }
    }
    const place = this.#places.get(table) ?? 0;
    const lineage = this.#lineages.minted(table, place);
    const embedded = new Embedded(
      {},
      undefined,
      undefined,
      lineage,
      await this.#lineages.refs(table, value),
    );
    const known = this.installation.known(table, value, embedded);
    const born =
      known === undefined
        ? undefined
        : this.#units.born(this.recorded?.placing, table, known.room, Object.keys(value));
    const filed = decodeValue((born === undefined ? embedded : embedded.placing([born])).value);
    const written = filed === undefined ? value : { ...value, [EMBEDDED]: filed };
    const checks = await this.audiences.checks(table, value, null);
    const id = await this.#db.insert(table, written);
    this.#places.set(table, place + 1);
    this.#inserted.push({ table, id });
    let row: GenericDocument = { ...written, _id: id, _creationTime: 0 };
    this.#born.set(id, row);
    this.audiences.check(table, id, checks);
    if (lineage !== undefined) this.#lineages.inserted(table, id, lineage);
    const celled = this.#celled(table, id, Object.keys(value), Embedded.decode(null));
    this.#cell(table, id, celled);
    if (born === undefined) {
      const standing = Embedded.decode(row);
      const cells = this.#cells.get(table, id)?.cells;
      const placed = this.#units.unit(table, id, row, standing, celled, cells);
      if (placed !== undefined) {
        const reserved = standing.placing([placed.unit]).value ?? {};
        await this.#db.patch(table, id, { [EMBEDDED]: reserved });
        row = { ...row, [EMBEDDED]: reserved };
        this.#born.set(id, row);
      }
    }
    this.#left.set(table, id, row);
    this.#envelop(table, id, null, value, Object.keys(value));
    if (this.installation.memberships.has(table)) this.#moved.add(table, id, "");
    return id;
  }

  /** {@link Hold}, {@link Inline} */
  async #patch(
    table: string,
    id: GenericId<string>,
    value: PatchValue<GenericDocument>,
  ): Promise<void> {
    const written = Object.keys(value);
    this.#touch(table, id);
    /** {@link Component} */
    if (this.#left.get(table, id) === undefined && !this.#judges(table, written)) {
      await this.#db.patch(table, id, value);
      const fields = written.filter((field) => !field.startsWith("_"));
      return this.#cell(table, id, { fields, stored: Embedded.decode(null) });
    }
    const current = await this.#current(table, id);
    if (current === null) return await this.#db.patch(table, id, value);
    const checks = await this.audiences.checks(table, value, current);
    await this.#landing(table, id, async () => {
      this.#collaborate(table, id, value, current, false);
      const next: GenericDocument = { ...current };
      for (const [field, held] of Object.entries(value))
        if (held === undefined) delete next[field];
        else next[field] = held;
      const owes =
        Object.keys(value).some((field) => this.#held.has(table, id, field)) &&
        !this.#queried.has(table) &&
        this.#admits(table, value, next);
      await this.#write(table, id, current, next, Object.keys(value), checks, async (embedded) => {
        const patch = embedded === null ? value : { ...value, ...embedded };
        if (owes) this.#owed = { table, id, patch };
        else await this.#db.patch(table, id, patch);
      });
    });
  }

  /** {@link Component} */
  #judges(table: string, written: readonly string[]): boolean {
    const { installation } = this;
    if (installation.roomed(table) || this.#accounted) return true;
    const merged = installation.mergeFields.get(table);
    const walk = installation.walks.get(table);
    const readers = installation.memberships.get(table);
    const judged = new Set([
      ...[...(installation.sealed.get(table)?.values() ?? [])].flatMap((each) => [
        each.field,
        each.audience,
      ]),
      ...(readers === undefined ? [] : [readers.field, readers.audience]),
    ]);
    return written.some(
      (field) => judged.has(field) || merged?.has(field) === true || walk?.names(field) === true,
    );
  }

  /** docs/spec/runtime/limits/fields.yaml, Fits: a refused write lands none of its held edits */
  async #landing(table: string, id: string, write: () => Promise<void>): Promise<void> {
    const fields = this.installation.mergeFields.get(table)?.keys() ?? [];
    const held = Array.from(fields, (field) => [field, this.#held.get(table, id, field)] as const);
    const typed = this.#typed.length;
    try {
      await write();
    } catch (error) {
      for (const [field, prior] of held)
        if (prior === undefined) this.#held.delete(table, id, field);
        else this.#held.set(table, id, field, prior);
      this.#typed.length = typed;
      throw error;
    }
  }

  /** docs/spec/principles.yaml, Convex; a patch Convex would refuse is made where it throws */
  #admits(table: string, value: PatchValue<GenericDocument>, next: GenericDocument): boolean {
    try {
      const { own, nesting } = Value.measure(next);
      if (own > LIMITS.documentBytes || Value.nested(nesting) !== undefined) return false;
    } catch {
      return false;
    }
    const document = this.installation.document(table);
    if (document === undefined) return true;
    const { _id, _creationTime, [EMBEDDED]: _reserved, ...fields } = next;
    let set: Record<string, unknown> = fields;
    let validator = document;
    if (document.type === "object") {
      const collaborative = this.installation.mergeFields.get(table);
      const names = Object.keys(value).filter(
        (name) => name !== EMBEDDED && collaborative?.has(name) !== true,
      );
      set = Object.fromEntries(
        names.flatMap((name) => (fields[name] === undefined ? [] : [[name, fields[name]]])),
      );
      validator = {
        type: "object",
        value: Object.fromEntries(
          names.flatMap((name) => {
            const declared = document.value[name];
            return declared === undefined ? [] : [[name, declared]];
          }),
        ),
      };
    }
    try {
      validateJson(set, validator, worded.document(table), this);
      return true;
    } catch {
      return false;
    }
  }

  /** {@link Hold}, {@link Inline} */
  async #replace(table: string, id: GenericId<string>, value: GenericDocument): Promise<void> {
    this.#touch(table, id);
    const current = await this.#current(table, id);
    if (current === null) return await this.#db.replace(table, id, value);
    const checks = await this.audiences.checks(table, value, null);
    await this.#landing(table, id, async () => {
      this.#collaborate(table, id, value, current, true);
      const next: GenericDocument = {
        ...value,
        _id: current._id,
        _creationTime: current._creationTime,
      };
      if (current[EMBEDDED] !== undefined) next[EMBEDDED] = current[EMBEDDED];
      await this.#write(table, id, current, next, undefined, checks, async (embedded) => {
        const kept = current[EMBEDDED] === undefined ? {} : { [EMBEDDED]: current[EMBEDDED] };
        await this.#db.replace(table, id, { ...value, ...kept, ...embedded });
        this.audiences.undefer(table, id);
      });
    });
  }

  /** {@link Inline}, {@link Inserted}, {@link Audience} */
  async #write(
    table: string,
    id: string,
    current: GenericDocument,
    next: GenericDocument,
    written: readonly string[] | undefined,
    checks: ReadonlyMap<string, Taken | undefined>,
    put: (embedded: { [EMBEDDED]: ConvexValue | undefined } | null) => Promise<void>,
  ): Promise<void> {
    const stored = Embedded.decode(current);
    const walk = this.installation.walks.get(table);
    const fields = written ?? [...new Set([...Object.keys(current), ...Object.keys(next)])];
    const restamps =
      this.installation.stray(table, current, stored) !== undefined ||
      (walk !== undefined && fields.some((field) => walk.names(field)));
    const filed = restamps
      ? await this.#lineages.restamped(table, current, next, stored, written)
      : undefined;
    const celled = this.#celled(table, id, fields, stored);
    const embedded = filed ?? stored;
    const placed = this.#units.unit(
      table,
      id,
      next,
      embedded,
      celled,
      this.#cells.get(table, id)?.cells,
    );
    let reserved: ConvexValue | undefined;
    let moved = false;
    if (placed !== undefined) {
      const { unit, units } = placed;
      reserved =
        (celled.stored.held === embedded.held
          ? embedded.housed(units, unit.room ?? embedded.room)
          : embedded.placing([unit])
        ).value ?? {};
      moved = true;
    } else if (filed !== undefined) {
      reserved = decodeValue(filed.value);
      moved = true;
    }
    if (moved)
      if (reserved === undefined) delete next[EMBEDDED];
      else next[EMBEDDED] = reserved;
    await put(moved ? { [EMBEDDED]: reserved } : null);
    this.#cell(table, id, celled);
    this.#left.set(table, id, next);
    this.audiences.check(table, id, checks);
    this.#envelop(table, id, current, next, fields);
    const readers = this.installation.memberships.get(table);
    if (
      readers !== undefined &&
      [readers.field, readers.audience].some((field) => !Object.is(current[field], next[field]))
    ) {
      this.#moved.add(table, id, "");
      this.#removal(table, id, readers, current);
    }
  }

  /** {@link Hold} */
  #collaborate(
    table: string,
    id: string,
    value: PatchValue<GenericDocument>,
    current: GenericDocument,
    whole: boolean,
  ): void {
    const declared = this.installation.mergeFields.get(table);
    if (declared === undefined) return;
    for (const field of whole ? declared.keys() : Object.keys(value)) {
      const definition = declared.get(field);
      if (definition === undefined || !(whole || Object.hasOwn(value, field))) continue;
      const held = Object.hasOwn(value, field) ? value[field] : undefined;
      this.#writes.present(table, field, held, definition.optional === true);
      if (this.#writes.veils(value, current, field)) {
        this.#held.delete(table, id, field);
        if (held === undefined && current[field] !== undefined) value[field] = current[field];
        continue;
      }
      if (held !== undefined) {
        this.#writes.check(table, field, held);
        /** docs/spec/fields/merge.yaml, Assigned */
        value[field] = this.#born.has(id) ? this.#named(table, field, held) : held;
        if (definition.kind !== "count") this.#typed.push({ table, field, value: held });
      }
      this.#note(
        table,
        id,
        field,
        current,
        held === undefined ? { kind: "removed" } : { kind: "value", value: value[field] },
      );
    }
  }

  /** {@link Hold} */
  #note(
    table: string,
    rowId: string,
    field: string,
    current: GenericDocument,
    written: HeldWrite["written"],
  ): void {
    /** docs/spec/fields/log.yaml, Inserted */
    if (this.#born.has(rowId)) return;
    const held = this.#held.get(table, rowId, field);
    const restored = this.#restoring.has(table, rowId, "") ? { restored: true as const } : {};
    if (held !== undefined) {
      this.#held.set(table, rowId, field, { ...held, written, ...restored });
      return;
    }
    const kind = HeldKind.decode(this.installation.kinds.get(table)?.get(field));
    if (kind === undefined) return;
    const entry = entryOf(current, field);
    this.#held.set(table, rowId, field, {
      table,
      rowId,
      field,
      kind,
      rest: 0,
      before: {
        value: valueOf(current, field, kind),
        ...(entry === undefined ? {} : { entry }),
        ...(current[field] === undefined ? { absent: true as const } : {}),
      },
      written,
      ...restored,
    });
  }

  #named(table: string, field: string, value: ConvexValue): ConvexValue {
    const kind = HeldKind.decode(this.installation.kinds.get(table)?.get(field));
    return kind === undefined ? value : Field.named(kind, value);
  }

  /** {@link Gone} */
  async #delete(table: string, id: GenericId<string>): Promise<void> {
    this.#touch(table, id);
    ensureReplicatedTable(this.installation.replicated, table);
    const audience = this.installation.audienced.has(table)
      ? await this.#lineages.lineage(table, id)
      : undefined;
    const fields = this.installation.kinds.get(table);
    /** docs/spec/mutations/revisions.yaml, Displaced */
    const row =
      this.recorded === undefined || fields === undefined
        ? null
        : await this.#opened(table, id, fields.keys());
    const readers = this.installation.memberships.get(table);
    const member = readers === undefined ? null : await this.#current(table, id);
    await this.#db.delete(table, id);
    if (fields !== undefined || audience === id)
      this.#drop({
        table,
        rowId: id,
        fields: [...(fields?.keys() ?? [])].map((field) => Lineage.ref(table, id, field)),
        ...(row === null ? {} : { row }),
      });
    if (audience !== undefined && audience !== id)
      this.#drop({ table, rowId: audience, fields: [] });
    if (readers !== undefined) this.#moved.add(table, id, "");
    if (readers !== undefined && member !== null) this.#removal(table, id, readers, member);
    this.effects.removed = true;
    this.#forget(table, id);
    this.#lineages.deleted(table, id);
    this.#left.set(table, id, null);
  }

  /** docs/spec/sync/keys.yaml, Told */
  #removal(members: string, member: string, readers: Readers, row: GenericDocument): void {
    const audience: unknown = row[readers.audience];
    const user: unknown = row[readers.field];
    if (typeof audience === "string" && typeof user === "string")
      this.#nested.removals.push({ members, member, audience, user });
  }

  #forget(table: string, id: string): void {
    this.audiences.undefer(table, id);
    this.#envelopes.delete(table, id);
    for (const field of this.installation.kinds.get(table)?.keys() ?? [])
      this.#held.delete(table, id, field);
  }

  /** {@link Joined} */
  #celled(table: string, id: string, fields: readonly string[], stored: Embedded): Celled {
    const named = fields.filter((field) => !field.startsWith("_"));
    return { fields: named, stored: this.#cells.get(table, id)?.stored ?? stored };
  }

  /** {@link Joined} */
  #cell(table: string, id: string, { fields, stored }: Celled): void {
    if (this.recorded !== undefined)
      for (const field of fields) this.#cellsWritten.add(table, id, field);
    if (this.installation.roomed(table) || this.#accounted) {
      const held = this.#cells.get(table, id) ?? { cells: new Set<string>(), stored };
      for (const field of fields) held.cells.add(field);
      this.#cells.set(table, id, held);
    }
  }

  /** {@link Audience} */
  #envelop(
    table: string,
    id: string,
    current: GenericDocument | null,
    next: GenericDocument,
    written: readonly string[],
  ): void {
    for (const { field, audience } of this.installation.concerned(table, written, current, next)) {
      if (
        current !== null &&
        Object.is(current[audience], next[audience]) &&
        Value.equal(current[field], next[field])
      )
        continue;
      const held =
        this.#envelopes.get(table, id) ??
        new Map<string, { audience: unknown; value: unknown } | undefined>();
      if (!held.has(field))
        held.set(
          field,
          current === null ? undefined : { audience: current[audience], value: current[field] },
        );
      this.#envelopes.set(table, id, held);
    }
  }

  /** docs/spec/sync/keys.yaml, Borne */
  async #sealing(): Promise<string[]> {
    const audiences = new Set(this.#nested.sealing);
    for (const [table, rowId, fields] of this.#envelopes.entries()) {
      const row = await this.#current(table, rowId);
      for (const field of fields.keys()) {
        const declared = this.installation.sealed.get(table)?.get(field);
        if (declared === undefined || row?.[field] === undefined) continue;
        const audience: unknown = row[declared.audience];
        const id =
          typeof audience === "string" ? this.#db.normalizeId(declared.table, audience) : null;
        if (id !== null && (await this.audiences.keyless(declared.table, id))) continue;
        audiences.add(declared.table);
      }
    }
    return [...audiences];
  }

  /** docs/spec/fields/sealed.yaml, Attached */
  async #attached(): Promise<Ran["attached"]> {
    const attached: Ran["attached"] = [];
    for (const [table, rowId, fields] of this.#envelopes.entries())
      for (const [field, prior] of fields) {
        const declared = this.installation.sealed.get(table)?.get(field);
        if (declared === undefined || !Audiences.filed(declared.validator)) continue;
        const row = await this.#current(table, rowId);
        const storageId: unknown = row?.[field];
        const audience: unknown = row?.[declared.audience];
        if (typeof storageId !== "string" || typeof audience !== "string") continue;
        const kept = prior?.value === storageId;
        if (kept && prior?.audience === audience) continue;
        const id = this.#db.normalizeId(declared.table, audience);
        if (id === null) continue;
        const place = `${table}.${field} of ${rowId}`;
        if (!kept)
          attached.push({
            storageId,
            table: declared.table,
            row: await this.#lineages.lineage(declared.table, id),
            place,
          });
        else if (!(await this.audiences.keyless(declared.table, id)))
          throw hostedError(
            "EMBEDDED_INVALID_ARGUMENT",
            `${place} names a file sealed to the audience the row leaves: name one sealed to the audience it enters.`,
          );
      }
    return attached;
  }

  /** {@link Audience}, {@link Rooted} */
  async #senders(): Promise<AudienceHandle[]> {
    const senders = new Map<string, AudienceHandle>();
    const keep = (handle: AudienceHandle) =>
      senders.set(`${handle.table}\u0000${handle.row}\u0000${handle.handle}`, handle);
    for (const handle of this.#nested.senders) keep(handle);
    for (const [table, id, fields] of this.#envelopes.entries()) {
      const row = await this.#current(table, id);
      if (row === null) continue;
      for (const field of fields.keys()) {
        const sealed = this.installation.sealed.get(table)?.get(field);
        if (sealed === undefined) continue;
        const handle = await this.audiences.sender(sealed, row[sealed.field], row);
        if (handle !== undefined) keep(handle);
      }
    }
    return [...senders.values()];
  }

  /** {@link Joined} */
  async #lodged(): Promise<RoomUnit[]> {
    const units: RoomUnit[] = [...this.#nested.units];
    for (const [table, id, { cells }] of this.#cells.entries()) {
      const row = await this.#current(table, id);
      units.push({
        ...this.#units.lodged(table, id, row ?? undefined, cells),
        ...(this.#born.has(id) ? { inserted: true as const } : {}),
      });
    }
    return units;
  }
}
