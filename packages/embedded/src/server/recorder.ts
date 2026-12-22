import type { GenericId, Value as ConvexValue } from "convex/values";
import type {
  GenericDataModel,
  GenericDocument,
  GenericQueryCtx,
  PaginationResult,
} from "convex/server";

import { hostedError, limited } from "../lib/error";
import { ensureReplicatedTable } from "../schema/define";
import { fieldValue } from "../schema/field";
import { EMBEDDED, Embedded } from "../schema/embedded";
import { pointerPart } from "../schema/id";
import { root } from "../schema/disclosure";
import { DocumentSize } from "../lib/size";
import { decodeValue } from "../runtime/context/values";
import { Pointer } from "../lib/pointer";
import { Lineage } from "../component/sequenced/lineage";
import { Field } from "../component/chunked/field";
import { Value } from "../client/value";
import { emptyValue } from "../sequence/schema";
import { equalValues } from "../sequence/values";
import { HeldKind } from "./held";
import { Veiled } from "./veiled";
import type { Usage } from "../lib/limit";
import type { Views } from "./views";
import type { Bases } from "./bases";
import type { Installation } from "./installation";
import {
  Capture,
  DELETE_FIELD,
  assignField,
  bounded,
  memberKey,
  memberOf,
  type HostedWriter,
  type PatchValue,
} from "./capture";
import type { Gone } from "../../../../docs/spec/sync/keys.yaml";
import type { Explicit } from "../../../../docs/spec/principles.yaml";
import type { Born, Inserted, Removed, Rendered } from "../../../../docs/spec/fields/log.yaml";
import type { Audience, Stated } from "../../../../docs/spec/fields/sealed.yaml";
import type { Assigned } from "../../../../docs/spec/fields/merge.yaml";
import type { Inline } from "../../../../docs/spec/fields/lineage.yaml";
import type { Single } from "../../../../docs/spec/queries/pagination.yaml";
import type { Seated } from "../../../../docs/spec/mutations/nested.yaml";
import type { Owned } from "../../../../docs/spec/mutations/replay.yaml";

type Address<V> =
  | [id: GenericId<string>, value: V]
  | [table: string, id: GenericId<string>, value: V];

export interface Owed {
  readonly table: string;
  readonly id: GenericId<string>;
  readonly plain: PatchValue<GenericDocument>;
  readonly bytes: number;
  /** {@link Snapshot} */
  readonly stood: number;
}

export interface Compared {
  readonly held: unknown;
  readonly unmoved: boolean;
}

export interface Render {
  readonly table: string;
  readonly rowId: string;
  readonly field: string;
  readonly value: unknown;
  readonly compared?: Compared;
}

type Rows = Map<string, { table: string; id: string; fields: Map<string, unknown> }>;

function fieldsOf(rows: Rows, table: string, id: string): Map<string, unknown> {
  const held = rows.get(memberKey(table, id));
  if (held !== undefined) return held.fields;
  const fields = new Map<string, unknown>();
  rows.set(memberKey(table, id), { table, id, fields });
  return fields;
}

/** {@link Explicit}, {@link Seated} */
export class Recorder extends Capture implements HostedWriter {
  /** {@link Seated} */
  #owed: Map<string, Owed> | undefined;
  protected override readonly hosted: ReadonlySet<string>;

  constructor(
    ctx: Pick<GenericQueryCtx<GenericDataModel>, "db" | "runQuery" | "meta">,
    installation: Installation,
    source: Bases | undefined,
    private readonly writes: HostedWriter,
    views?: Views,
  ) {
    super(ctx, installation, source, false, undefined, views);
    this.hosted = new Set(installation.remoteTables);
  }

  /** {@link Single} */
  override async paginated(
    read: () => Promise<PaginationResult<GenericDocument>>,
  ): Promise<PaginationResult<GenericDocument>> {
    return await read();
  }

  /** {@link Snapshot} */
  protected override async projected(
    table: string,
    values: GenericDocument[],
    queried: boolean,
    met: readonly string[],
  ): Promise<GenericDocument[]> {
    const declared = this.installation.mergeFields.get(table);
    const out: GenericDocument[] = [];
    for (const value of values)
      out.push(
        this.entered(table, value, await this.overlaid(table, value, declared), queried, met),
      );
    return out;
  }

  get vars(): HostedWriter["vars"] {
    return this.writes.vars;
  }

  async insert<T extends string>(table: T, handed: GenericDocument): Promise<GenericId<T>> {
    if (this.hosted.has(table)) {
      const value = owned(handed);
      return await this.turn.write(() => this.writes.insert(table, value));
    }
    ensureReplicatedTable(this.installation.tableNames, table);
    const value = Capture.bare(owned(handed));
    return await this.turn.write(() => this.#insert(table, value));
  }

  async #insert<T extends string>(table: T, value: GenericDocument): Promise<GenericId<T>> {
    const declared = this.installation.mergeFields.get(table);
    if (declared !== undefined)
      for (const field of declared.keys()) {
        const held = fieldValue(value, field);
        if (held !== undefined && Veiled.decode(held) === undefined)
          assignField(value, field, await this.#named(table, field, held));
      }
    /** {@link Inline} */
    const lineage = this.lineages.minted(table, this.ledger.next(table));
    const filed = decodeValue(
      new Embedded({}, undefined, undefined, lineage, await this.lineages.refs(table, value)).value,
    );
    const written = filed === undefined ? value : { ...value, [EMBEDDED]: filed };
    const id = await this.writes.insert(table, written).catch((error: unknown) => {
      throw limited(error);
    });
    await this.#plain(table, value, null, id);
    if (lineage !== undefined) this.lineages.inserted(table, id, lineage);
    this.inserted.set(id, written);
    this.cell(table, id, Object.keys(value), Embedded.decode(null));
    this.ledger.insert(table, id);
    if (declared !== undefined) this.recordInitialMerge(declared, table, id, value);
    return id;
  }

  /** {@link Audience}, {@link Stated} */
  async #plain(
    table: string,
    value: Record<string, unknown>,
    current: GenericDocument | null,
    rowId: string,
  ): Promise<void> {
    for (const sealed of this.installation.sealed.get(table) ?? []) {
      const named = Object.hasOwn(value, sealed.field);
      const moved = Object.hasOwn(value, sealed.audience);
      if (!named && !moved) continue;
      const key = `${memberKey(table, rowId)}\u0000${sealed.field}`;
      const staged = current === null ? undefined : this.ledger.staged(table, rowId, sealed.field);
      const held = named ? value[sealed.field] : (staged ?? current?.[sealed.field]);
      if (held === undefined || held === null || held instanceof ArrayBuffer) {
        this.deferred?.delete(key);
        continue;
      }
      const row = moved ? value[sealed.audience] : current?.[sealed.audience];
      const id = typeof row === "string" ? this.real.normalizeId(sealed.table, row) : null;
      const enveloped =
        Recorder.#filed(sealed.validator) && typeof held === "string"
          ? (
              await this.ask.runQuery(this.installation.component.protocol.sealed, {
                storageIds: [held],
              })
            ).length > 0
          : false;
      await this.audience(
        key,
        sealed.table,
        id,
        !enveloped,
        enveloped
          ? `${table}.${sealed.field} names a sealed file in a keyless audience: only a plain file is named there.`
          : `${table}.${sealed.field} holds a plain value in a keyed audience: only a keyless audience's sealed field is plain.`,
      );
    }
  }

  /** {@link Stated} */
  static #filed(this: void, validator: string): boolean {
    const decoded: unknown = JSON.parse(validator);
    return (
      typeof decoded === "object" &&
      decoded !== null &&
      Reflect.get(decoded, "type") === "id" &&
      Reflect.get(decoded, "tableName") === "_storage"
    );
  }

  /** {@link Assigned} */
  async #named(table: string, field: string, value: ConvexValue): Promise<ConvexValue> {
    const kind = HeldKind.decode(this.installation.kinds.get(table)?.get(field));
    return kind === undefined ? value : await Field.named(kind, value);
  }

  async patch(...address: Address<PatchValue<GenericDocument>>): Promise<void> {
    const [table, id, value] = this.write(address);
    await this.turn.write(() => this.#patch(table, id, value), false);
  }

  async #patch(
    table: string,
    id: GenericId<string>,
    value: PatchValue<GenericDocument>,
  ): Promise<void> {
    if (this.hosted.has(table)) return await this.writes.patch(table, id, value);
    const current = await this.row(table, id);
    await this.#plain(table, value, current, id);
    this.collaborative(table, id, value, false);
    const merged = this.installation.mergeFields.get(table);
    const presence = this.#presence(table, value, false, current);
    this.unkeyed(table, id, current, presence);
    if (
      presence.size === 0 &&
      Object.keys(value).every(
        (field) => merged?.has(field) === true && Veiled.decode(value[field]) === undefined,
      )
    ) {
      if (current === null)
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", `Update on nonexistent document ID ${id}`);
      this.ledger.track(table, id, false);
      return;
    }
    const plain = this.plainValue(table, value);
    const stored = Embedded.decode(current);
    this.cell(table, id, Object.keys(plain), stored);
    this.#keep(
      plain,
      current,
      (field) => Object.hasOwn(plain, root(field)),
      Object.keys(plain).filter((top) => this.installation.mergeFields.get(table)?.has(top) === true),
    );
    for (const [field, held] of presence) assignField(plain, field, held);
    const patched: GenericDocument = { ...current };
    for (const [field, held] of Object.entries(plain))
      if (held === undefined) delete patched[field];
      else patched[field] = held;
    const embedded = patched[EMBEDDED] === current?.[EMBEDDED] ? stored : Embedded.decode(patched);
    const filed =
      current === null
        ? undefined
        : await this.#referenced(table, current, patched, embedded, Object.keys(plain));
    if (filed !== undefined) {
      const value = decodeValue(filed.value);
      plain[EMBEDDED] = value;
      if (value === undefined) delete patched[EMBEDDED];
      else patched[EMBEDDED] = value;
    }
    this.ledger.track(
      table,
      id,
      true,
      this.differs(table, id, current, patched, Object.keys(plain)),
    );
    const placed = this.placement(table, id, patched, filed ?? embedded);
    if (placed !== undefined) {
      plain[EMBEDDED] = placed;
      patched[EMBEDDED] = placed;
    }
    if (this.#owed !== undefined) {
      const fresh = new Set([
        ...Object.keys(plain),
        ...(this.heads.get(memberKey(table, id))?.keys() ?? []),
      ]);
      bounded(
        this.headed(table, id, patched, (field) => Object.hasOwn(plain, root(field))),
        id.length,
        new Set(Object.keys(current ?? {}).filter((field) => !fresh.has(field))),
      );
    }
    this.move(table, current, patched);
    await this.#write(table, id, plain, { current, patched });
    this.wrote(table, id, current === null ? undefined : patched);
  }

  /** {@link Inline} */
  async #referenced(
    table: string,
    current: GenericDocument,
    next: GenericDocument,
    embedded: Embedded,
    written?: readonly string[],
  ): Promise<Embedded | undefined> {
    const was = current[EMBEDDED] === next[EMBEDDED] ? embedded : Embedded.decode(current);
    let value: GenericDocument = next;
    let roots: Set<string> | undefined;
    if (written !== undefined) {
      value = {};
      roots = new Set();
      for (const field of written) {
        roots.add(pointerPart(field));
        if (Object.hasOwn(next, field)) value[field] = next[field];
      }
    }
    const found = await this.lineages.refs(table, value, (path, id) =>
      new Pointer(path).read(current) === id ? (was.refs[path] ?? id) : undefined,
    );
    const kept: [string, string][] = [];
    for (const [path, lineage] of Object.entries(was.refs)) {
      const end = path.indexOf("/", 1);
      if (roots !== undefined && !roots.has(path.slice(1, end === -1 ? undefined : end)))
        kept.push([path, lineage]);
    }
    if (was === embedded && kept.length === Object.keys(was.refs).length) {
      let same = true;
      for (const path in found) same &&= embedded.refs[path] === found[path];
      if (same) return undefined;
    }
    const refs = Object.fromEntries(
      [...kept, ...Object.entries(found)].sort(([left], [right]) => left.localeCompare(right)),
    );
    const held = Object.keys(embedded.refs);
    if (
      held.length === Object.keys(refs).length &&
      held.every((path) => refs[path] === embedded.refs[path])
    )
      return undefined;
    return embedded.filed(embedded.lineage, refs);
  }

  #keep(
    plain: Record<string, unknown>,
    current: GenericDocument | null,
    named: (field: string) => boolean,
    fields: Iterable<string>,
  ): void {
    if (current === null) return;
    if (named(EMBEDDED))
      if (Object.hasOwn(current, EMBEDDED)) plain[EMBEDDED] = current[EMBEDDED];
      else Reflect.deleteProperty(plain, EMBEDDED);
    for (const field of fields) {
      if (!named(field) || Veiled.decode(plain[field]) !== undefined) continue;
      const held = fieldValue(current, field);
      if (held !== undefined) assignField(plain, field, held);
    }
  }

  async replace(...address: Address<GenericDocument>): Promise<void> {
    const [table, id, value] = this.write(address);
    await this.turn.write(() => this.#replace(table, id, value));
  }

  async #replace(table: string, id: GenericId<string>, value: GenericDocument): Promise<void> {
    if (this.hosted.has(table)) return await this.writes.replace(table, id, value);
    this.undefer(table, id);
    await this.#plain(table, value, null, id);
    this.collaborative(table, id, value, true);
    this.ledger.track(table, id, true, false);
    this.replaced.add(memberKey(table, id));
    const next: GenericDocument = this.plainValue(table, value);
    const current = await this.row(table, id);
    const stored = Embedded.decode(current);
    this.cell(table, id, Object.keys(next), stored);
    const presence = this.#presence(table, value, true, current);
    this.unkeyed(table, id, current, presence);
    this.#keep(
      next,
      current,
      (field) => !presence.has(field),
      this.installation.mergeFields.get(table)?.keys() ?? [],
    );
    for (const [field, held] of presence) if (held !== undefined) assignField(next, field, held);
    const embedded = next[EMBEDDED] === current?.[EMBEDDED] ? stored : Embedded.decode(next);
    const filed =
      current === null ? undefined : await this.#referenced(table, current, next, embedded);
    const refiled = filed === undefined ? undefined : decodeValue(filed.value);
    if (refiled !== undefined) next[EMBEDDED] = refiled;
    else if (filed !== undefined) delete next[EMBEDDED];
    if (
      this.differs(
        table,
        id,
        current,
        current === null
          ? next
          : { ...next, _id: current._id, _creationTime: current._creationTime },
      )
    )
      this.ledger.track(table, id, true, true);
    const placed = this.placement(table, id, next, filed ?? embedded);
    if (placed !== undefined) next[EMBEDDED] = placed;
    this.move(table, current, next);
    await this.writes.replace(table, id, next).catch((error: unknown) => {
      throw limited(error);
    });
    this.wrote(
      table,
      id,
      current === null
        ? undefined
        : { ...next, _id: current._id, _creationTime: current._creationTime },
    );
  }

  async delete(
    ...address: [id: GenericId<string>] | [table: string, id: GenericId<string>]
  ): Promise<void> {
    const [table, id] = address.length === 2 ? address : this.located(address[0]);
    await this.turn.write(() => this.#delete(table, id));
  }

  async #delete(table: string, id: GenericId<string>): Promise<void> {
    if (this.hosted.has(table)) return await this.writes.delete(table, id);
    this.ledger.track(table, id, true);
    this.ledger.drop(table, id);
    this.undefer(table, id);
    /** {@link Gone} */
    const audience = this.installation.audienced.has(table)
      ? await this.lineages.lineage(table, id)
      : undefined;
    await this.writes.delete(table, id);
    this.wrote(table, id, null);
    const fields = this.installation.kinds.get(table);
    if (fields !== undefined || audience === id)
      this.dropped.push({
        table,
        rowId: id,
        fields: [...(fields?.keys() ?? [])].map((field) => Lineage.ref(table, id, field)),
      });
    if (audience !== undefined && audience !== id)
      this.dropped.push({ table, rowId: audience, fields: [] });
  }

  /** {@link Rendered}, {@link Seated} */
  async render(writes: readonly Render[]): Promise<void> {
    const rows: Rows = new Map();
    const compared = new Map<string, Compared>();
    for (const { table, rowId, field, value, compared: known } of writes) {
      const id = this.real.normalizeId(table, rowId);
      if (id === null) continue;
      const at = `${memberKey(table, id)}\u0000${field}`;
      this.stored.add(at);
      this.stands?.stands.take(table, id, field);
      fieldsOf(rows, table, id).set(field, value);
      if (known === undefined) compared.delete(at);
      else compared.set(at, known);
    }
    await this.#put(rows, false, compared);
  }

  async #put(
    rows: Rows,
    holding: boolean,
    compared: ReadonlyMap<string, Compared> = new Map(),
    stood: ReadonlySet<string> = new Set(),
  ): Promise<number> {
    const located = [...rows.values()].map(({ table, id, fields }) => ({
      table,
      fields,
      id: this.real.normalizeId(table, id),
    }));
    const read = await Promise.all(
      located.map(async ({ table, id }) => (id === null ? null : await this.row(table, id))),
    );
    let put = 0;
    for (const [at, { table, id, fields }] of located.entries()) {
      const current = read[at] ?? null;
      if (id === null || current === null) continue;
      const key = memberKey(table, id);
      const held = this.before.get(key) ?? new Map<string, ConvexValue | undefined>();
      const own = [...fields.keys()].some((field) => !stood.has(`${key}\u0000${field}`));
      if (holding && own) this.before.set(key, held);
      const stored: GenericDocument = { ...current };
      const tops = new Set<string>();
      for (const [field, value] of fields) {
        const before = fieldValue(current, field);
        const seat = stood.has(`${key}\u0000${field}`);
        if (holding && !seat && !held.has(field)) {
          const run = this.stands?.stands.take(table, id, field);
          held.set(field, run === undefined ? before : run.before);
        }
        const known = compared.get(`${key}\u0000${field}`);
        if (
          known !== undefined && known.held === before
            ? known.unmoved
            : Value.equal(before ?? null, value ?? null)
        )
          continue;
        if (holding && seat) this.stands?.stands.seat(table, id, field, before, value);
        assignField(stored, field, value === undefined ? DELETE_FIELD : value);
        tops.add(root(field));
      }
      if (tops.size === 0) continue;
      const filed = await this.#referenced(table, current, stored, Embedded.decode(stored));
      if (filed !== undefined) {
        if (holding && !held.has(EMBEDDED)) held.set(EMBEDDED, fieldValue(current, EMBEDDED));
        assignField(stored, EMBEDDED, decodeValue(filed.value) ?? DELETE_FIELD);
        tops.add(EMBEDDED);
      }
      if (this.#owed !== undefined) bounded(stored, id.length);
      await this.#write(table, id, Object.fromEntries([...tops].map((top) => [top, stored[top]])), {
        current,
        patched: stored,
      });
      this.wrote(table, id, stored);
      put++;
    }
    return put;
  }

  /** {@link Seated}, {@link Inserted} */
  async seat(
    views: readonly {
      table: string;
      rowId: string;
      field: string;
      value: ConvexValue | undefined;
    }[] = [],
    inserted = false,
  ): Promise<number> {
    const rows: Rows = new Map();
    for (const { table, rowId, field, value } of views)
      fieldsOf(rows, table, rowId).set(field, value);
    for (const { table, id, fields } of this.ledger.unseated(inserted, this.born))
      for (const { field, value } of fields) {
        if (value === null || value === undefined || !this.ledger.inserted(id)) {
          fieldsOf(rows, table, id).set(field, value ?? undefined);
          continue;
        }
        // {@link Born}
        const named = await this.#named(table, field, value);
        this.ledger.seed(table, id, field, named);
        fieldsOf(rows, table, id).set(field, named);
      }
    for (const { table, id } of rows.values()) this.ledger.seated(table, id);
    const stood = inserted ? new Set<string>() : this.#stood(rows);
    const put = await this.#put(rows, true, new Map(), stood);
    const lifted = inserted ? 0 : await this.#lift();
    return put + lifted;
  }

  /** {@link Seated} */
  #stood(rows: Rows): Set<string> {
    const out = new Set<string>();
    const stands = this.stands;
    if (stands === undefined) return out;
    for (const { table, rowId, fields } of stands.stands.read(stands.rows)) {
      const key = memberKey(table, rowId);
      const heads = this.heads.get(key);
      const seats = stands.stands.seats(table, rowId);
      for (const [field, read] of fields) {
        const at = `${key}\u0000${field}`;
        if (this.forgotten.has(at) || heads?.has(field) === true) continue;
        if (this.ledger.has(table, rowId, field)) continue;
        const seat = seats?.get(field);
        if (seat !== undefined && Value.equal(seat.value ?? null, read)) continue;
        fieldsOf(rows, table, rowId).set(field, read);
        out.add(at);
        this.forgotten.add(at);
      }
    }
    return out;
  }

  /** {@link Seated} */
  async #lift(): Promise<number> {
    const rows: Rows = new Map();
    for (const [key, fields] of this.heads) {
      const { table, rowId } = memberOf(key);
      for (const [field, read] of fields) {
        if (this.ledger.has(table, rowId, field)) continue;
        fieldsOf(rows, table, rowId).set(field, read);
        this.raised.add(`${key}\u0000${field}`);
        this.stands?.stands.take(table, rowId, field);
        fields.delete(field);
      }
      if (fields.size === 0) this.heads.delete(key);
    }
    return rows.size === 0 ? 0 : await this.#put(rows, false);
  }

  /** {@link Seated}, {@link Born} */
  async unseat(): Promise<number> {
    const inserted = this.made;
    const rows: Rows = new Map();
    for (const [key, fields] of this.before) {
      if (inserted.has(key)) continue;
      const { table, rowId } = memberOf(key);
      for (const [field, value] of fields) {
        const at = `${key}\u0000${field}`;
        if (!this.stored.has(at) && !this.born.has(at) && !this.departed.has(at))
          fieldsOf(rows, table, rowId).set(field, value);
      }
    }
    return await this.#put(rows, false);
  }

  /** {@link Seated} */
  get owes(): boolean {
    return (this.#owed?.size ?? 0) > 0;
  }

  /** {@link Seated} */
  get owing(): readonly Owed[] {
    return [...(this.#owed?.values() ?? [])];
  }

  /** {@link Seated} */
  get unwritten(): Partial<Usage> {
    return Recorder.unwritten(this.#owed?.values() ?? []);
  }

  static unwritten(this: void, owed: Iterable<Owed>): Partial<Usage> {
    let documentsWritten = 0;
    let bytesWritten = 0;
    for (const { bytes } of owed) {
      documentsWritten += 1;
      bytesWritten += bytes;
    }
    return { documentsWritten, bytesWritten };
  }

  /** {@link Seated} */
  defer(): void {
    this.#owed ??= new Map();
  }

  /** {@link Seated} */
  async #write(
    table: string,
    id: GenericId<string>,
    plain: PatchValue<GenericDocument>,
    { current, patched }: { current: GenericDocument | null; patched: GenericDocument },
  ): Promise<void> {
    if (this.#owed === undefined)
      return await this.writes.patch(id, plain).catch((error: unknown) => {
        throw limited(error);
      });
    const key = memberKey(table, id);
    const held = this.#owed.get(key);
    this.#owed.set(key, {
      table,
      id,
      plain: { ...held?.plain, ...plain },
      bytes: DocumentSize.value(patched),
      stood: held?.stood ?? (current === null ? 0 : DocumentSize.value(current)),
    });
  }

  /** {@link Seated} */
  async flush(): Promise<void> {
    if (this.#owed === undefined) return;
    const owed = [...this.#owed.values()];
    this.#owed.clear();
    for (const { id, plain } of owed) await this.writes.patch(id, plain);
  }

  /** {@link Seated} */
  release(): Owed[] {
    const owed = [...(this.#owed?.values() ?? [])];
    this.#owed = undefined;
    return owed;
  }

  private located(id: GenericId<string>): [table: string, id: GenericId<string>] {
    const [table, known] = this.lineages.address(id, this.tables);
    if (table === undefined || known === undefined) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "Unable to resolve the table for an unqualified document ID.",
      );
    }
    return [table, known];
  }

  private write<V extends PatchValue<GenericDocument>>(
    address: Address<V>,
  ): [table: string, id: GenericId<string>, value: V] {
    if (address.length === 2) {
      if (typeof address[1] === "string")
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", "A table write needs the document value.");
      return [...this.located(address[0]), owned(address[1])];
    }
    const [table, id, value] = address;
    if (value === undefined)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "A table write needs the document value.");
    return [table, id, owned(value)];
  }

  /** {@link Removed} */
  #presence(
    table: string,
    value: PatchValue<GenericDocument>,
    whole: boolean,
    current: GenericDocument | null,
  ): Map<string, ConvexValue | undefined> {
    const out = new Map<string, ConvexValue | undefined>();
    const kinds = this.installation.kinds.get(table);
    for (const field of whole ? (kinds?.keys() ?? []) : Object.keys(value)) {
      const kind = HeldKind.decode(kinds?.get(field));
      if (kind === undefined) continue;
      const written: ConvexValue | undefined = value[field];
      const held: ConvexValue | undefined = current?.[field];
      if (written === undefined) {
        if ((whole || Object.hasOwn(value, field)) && held !== undefined) out.set(field, undefined);
      } else if (held === undefined && equalValues(written, emptyValue(kind) ?? null))
        out.set(field, written);
    }
    return out;
  }

  private plainValue<T extends PatchValue<GenericDocument>>(table: string, value: T): T {
    const fields = this.installation.mergeFields.get(table);
    if (!fields || fields.size === 0) return value;
    const plain: T = { ...value };
    for (const field of Object.keys(value))
      if (fields.has(field) && Veiled.decode(plain[field]) === undefined)
        assignField(plain, field, DELETE_FIELD);
    return plain;
  }

  private recordInitialMerge(
    declared: ReadonlyMap<string, unknown>,
    table: string,
    id: string,
    value: GenericDocument,
  ): void {
    for (const field of declared.keys()) {
      const seeded = fieldValue(value, field);
      if (seeded !== undefined && Veiled.decode(seeded) === undefined)
        this.ledger.seed(table, id, field, seeded);
    }
  }
}

/** {@link Owned} */
function owned<V extends PatchValue<GenericDocument>>(value: V): V {
  const copy: V = { ...value };
  for (const field of Object.keys(copy)) {
    const held: unknown = copy[field];
    if (typeof held === "object" && held !== null) assignField(copy, field, Value.clone(held));
  }
  return copy;
}
