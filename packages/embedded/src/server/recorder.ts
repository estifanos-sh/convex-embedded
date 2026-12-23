import type { GenericId, ValidatorJSON, Value as ConvexValue } from "convex/values";
import type {
  GenericDataModel,
  GenericDocument,
  GenericQueryCtx,
  PaginationResult,
} from "convex/server";

import { ApplicationError, hostedError, limited, mistaken } from "../lib/error";
import { validateJson, worded } from "../client/validate";
import { validatorText, valueText } from "../client/shown";
import type { Reserved } from "../../../../docs/spec/runtime/schema.yaml";
import { Cells } from "../lib/cells";
import { Hex } from "../lib/digest";
import { Reader } from "../lib/reader";
import { Rows } from "../lib/rows";
import { TableNumber } from "../lib/table";
import { fieldValue } from "../schema/field";
import { EMBEDDED, Embedded, type Placement } from "../schema/embedded";
import type { UnitPlacement } from "../component/placing";
import type { RoomUnit } from "../component/room";
import { Pairs } from "../schema/pairs";
import type { SealedHandle } from "../component/senders";
import { root } from "../schema/disclosure";
import { record } from "../lib/record";
import { DocumentSize } from "../lib/size";
import { copied, decodeValue } from "../runtime/context/values";
import { Lineage } from "../component/sequenced/lineage";
import { Field } from "../component/chunked/field";
import { Value } from "../client/value";
import { emptyValue } from "../sequence/schema";
import { equalValues } from "../sequence/values";
import { HeldKind } from "./held";
import { Veiled } from "./veiled";
import type { Usage } from "../lib/limit";
import type { Views } from "./views";
import { Writes } from "./writes";
import type { Bases } from "./bases";
import type { Installation } from "./installation";
import type { Pointed } from "./tally";
import type { Ranged } from "./query";
import type { Refiled } from "./batch";
import {
  Capture,
  DELETE_FIELD,
  assignField,
  bounded,
  type HostedWriter,
  type Celled,
  type PatchValue,
  type Taken,
} from "./capture";
import type { Gone } from "../../../../docs/spec/sync/keys.yaml";
import type { Explicit, NoLoss } from "../../../../docs/spec/principles.yaml";
import type { Born, Inserted, Removed, Rendered } from "../../../../docs/spec/fields/log.yaml";
import type { Joined, Inserted as InsertedRule } from "../../../../docs/spec/sync/peers.yaml";
import type { Audience, Stated } from "../../../../docs/spec/fields/sealed.yaml";
import type { Located } from "../../../../docs/spec/runtime/dispatch.yaml";
import type { Assigned } from "../../../../docs/spec/fields/merge.yaml";
import type { Inline } from "../../../../docs/spec/fields/lineage.yaml";
import type { Single } from "../../../../docs/spec/queries/pagination.yaml";
import type { Nested } from "../../../../docs/spec/runtime/meta.yaml";
import type { Seated, Serial } from "../../../../docs/spec/mutations/nested.yaml";
import type { Overlay } from "./overlay";
import type { Deployment, Owned } from "../../../../docs/spec/mutations/replay.yaml";

/** The bytes of an envelope's sender handle (fields/sealed.yaml, Envelope). */
const HANDLE = 8;

/** {@link Removed} */
const UNCHANGED: ReadonlyMap<string, ConvexValue | undefined> = new Map();

type Address<V> =
  | [id: GenericId<string>, value: V]
  | [table: string, id: GenericId<string>, value: V];

/** {@link Joined} */
interface Lodged {
  readonly cells: Set<string>;
  readonly placed:
    | { readonly kind: "joined"; readonly unit: RoomUnit }
    | { readonly kind: "rewritten" };
}

/** {@link Reserved} */
interface Claimed {
  readonly table: string;
  readonly value: PatchValue<GenericDocument>;
  readonly document: ValidatorJSON;
}

/** {@link NoLoss} */
interface Rewrite {
  readonly current: GenericDocument | null;
  readonly next: GenericDocument;
  readonly checks: ReadonlyMap<string, Taken | undefined>;
  readonly merged: ReadonlyMap<string, ConvexValue | undefined>;
  readonly presence: ReadonlyMap<string, ConvexValue | undefined>;
  readonly written: Celled;
  readonly changed: boolean;
  readonly filed: Embedded | undefined;
}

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

type Written = Rows<Map<string, unknown>>;

function fieldsOf(rows: Written, table: string, id: string): Map<string, unknown> {
  const held = rows.get(table, id);
  if (held !== undefined) return held;
  const fields = new Map<string, unknown>();
  rows.set(table, id, fields);
  return fields;
}

/** {@link Explicit}, {@link Seated} */
export class Recorder extends Capture implements HostedWriter {
  /** {@link Seated} */
  #owed: Rows<Owed> | undefined;
  /** {@link Nested} */
  readonly #unread = new Rows<GenericId<string>>();
  /** {@link Inline} */
  readonly #refiled = new Rows<ArrayBuffer>();

  constructor(
    ctx: Pick<GenericQueryCtx<GenericDataModel>, "db" | "runQuery" | "meta">,
    installation: Installation,
    source: Bases | undefined,
    private readonly writes: HostedWriter,
    views?: Views,
    private readonly placing?: UnitPlacement,
    readonly accounted: boolean = placing?.accounted === true,
    private readonly standing?: Overlay,
  ) {
    super(ctx, installation, source, false, undefined, views);
  }

  /** {@link Deployment} */
  protected override hosts(table: string): boolean {
    return (
      (!this.installation.replicated.has(table) && !this.installation.local.has(table)) ||
      super.hosts(table)
    );
  }

  /** {@link Deployment} */
  protected override async unnamed(id: GenericId<string>): Promise<GenericDocument | null> {
    return TableNumber.decode(id) === undefined
      ? null
      : await this.turn.act(() => this.real.get(id));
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
    ranged: Ranged | undefined,
    met: readonly string[],
  ): Promise<GenericDocument[]> {
    const declared = this.installation.mergeFields.get(table);
    const out: GenericDocument[] = [];
    for (const value of values)
      out.push(
        this.entered(
          table,
          value,
          await this.overlaid(table, value, declared),
          ranged !== undefined,
          met,
        ),
      );
    return out;
  }

  get vars(): HostedWriter["vars"] {
    return this.writes.vars;
  }

  async insert<T extends string>(table: T, handed: GenericDocument): Promise<GenericId<T>> {
    if (handed === undefined) return await this.#refused("insert", [table]);
    const value = copied(handed, "dropped", "hosted");
    const claimed = this.#claimed(table, value);
    if (claimed !== undefined) throw this.#reserved(claimed);
    if (this.hosts(table) || record(value) === undefined)
      return await this.turn.write(() => this.writes.insert(table, value));
    return await this.turn.write(() => this.#insert(table, Capture.bare(value)));
  }

  async #insert<T extends string>(table: T, value: GenericDocument): Promise<GenericId<T>> {
    const declared = this.installation.mergeFields.get(table);
    if (declared !== undefined)
      for (const [field, { optional }] of declared) {
        const held = fieldValue(value, field);
        Recorder.present(table, field, held, optional === true);
        if (held !== undefined && Veiled.decode(held) === undefined) {
          const named = await this.#named(table, field, held);
          // docs/spec/principles.yaml, Convex
          new Writes(this, this.installation).fits(table, field, named);
          assignField(value, field, named);
        }
      }
    /** {@link Inline} */
    const lineage = this.lineages.minted(table, this.ledger.next(table));
    const embedded = new Embedded(
      {},
      undefined,
      undefined,
      lineage,
      await this.lineages.refs(table, value),
    );
    const known = this.installation.known(table, value, embedded);
    const placed =
      known === undefined ? undefined : this.#born(table, known.room, Object.keys(value));
    const filed = decodeValue((placed === undefined ? embedded : embedded.placing([placed])).value);
    const written = filed === undefined ? value : { ...value, [EMBEDDED]: filed };
    const checks = await this.#plain(table, value, null);
    const id = await this.writes.insert(table, written).catch((error: unknown) => {
      throw limited(error);
    });
    this.check(table, id, checks);
    if (lineage !== undefined) this.lineages.inserted(table, id, lineage);
    this.inserted.set(id, written);
    this.cell(table, id, this.celled(table, id, Object.keys(value), Embedded.decode(null)));
    this.ledger.insert(table, id);
    if (declared !== undefined) this.recordInitialMerge(declared, table, id, value);
    return id;
  }

  /** {@link Reserved} */
  #claimed(table: string | undefined, value: PatchValue<GenericDocument>): Claimed | undefined {
    if (table === undefined || value[EMBEDDED] === undefined) return undefined;
    const document = this.installation.document(table);
    if (document === undefined || !this.installation.replicated.has(table)) return undefined;
    return { table, value: { ...value }, document };
  }

  /** {@link Reserved} */
  #reserved({ table, value, document }: Claimed, current: GenericDocument = {}): ApplicationError {
    const { _id, _creationTime, [EMBEDDED]: _reserved, ...kept } = current;
    return new ApplicationError(
      worded.document(table)(
        `Object contains extra field \`${EMBEDDED}\` that is not in the validator.\n\nObject: ${valueText({ ...kept, ...value })}\nValidator: ${validatorText(document)}`,
      ),
    );
  }

  /** {@link InsertedRule} */
  #born(table: string, room: unknown, fields: readonly string[]): Placement | undefined {
    const { placing } = this;
    const cells = fields.filter((field) => !field.startsWith("_"));
    if (
      placing === undefined ||
      cells.length === 0 ||
      (!this.installation.roomed(table) && !placing.accounted)
    )
      return undefined;
    return placing.born(typeof room === "string" ? room : undefined, cells);
  }

  /** {@link Joined} */
  readonly #lodged = new Rows<Lodged>();

  /** {@link Joined} */
  lodge(units: readonly RoomUnit[], gone: readonly { table: string; rowId: string }[]): void {
    for (const { table, rowId } of gone) this.#rewrote(table, rowId);
    for (const unit of units) {
      const cells = this.#lodged.get(unit.table, unit.rowId)?.cells ?? new Set<string>();
      for (const cell of unit.cells) cells.add(cell);
      this.#lodged.set(unit.table, unit.rowId, { cells, placed: { kind: "joined", unit } });
    }
  }

  /** {@link Joined} */
  #rewrote(table: string, id: string): void {
    const prior = this.#lodged.get(table, id);
    if (prior?.placed.kind === "joined")
      this.#lodged.set(table, id, { cells: prior.cells, placed: { kind: "rewritten" } });
  }

  /** {@link Joined} */
  lodging(also: readonly { table: string; rowId: string }[]): RoomUnit[] {
    const written = new Rows<Set<string>>();
    const add = (table: string, rowId: string, cells: Iterable<string>) => {
      const held = written.get(table, rowId) ?? new Set<string>();
      for (const cell of cells) held.add(cell);
      written.set(table, rowId, held);
    };
    for (const [table, rowId, { cells }] of this.cells.entries()) add(table, rowId, cells);
    for (const [table, rowId, { cells }] of this.#lodged.entries()) add(table, rowId, cells);
    for (const { table, rowId } of also) add(table, rowId, []);
    const out: RoomUnit[] = [];
    for (const [table, rowId, cells] of written.entries()) {
      if (!this.installation.roomed(table) && !this.accounted) continue;
      const latest = this.#lodged.get(table, rowId)?.placed;
      if (latest?.kind === "joined") {
        out.push({ ...latest.unit, cells: [...cells] });
        continue;
      }
      const left = this.left(table, rowId);
      const embedded = Embedded.decode(left);
      const room = this.installation.room(table, rowId, left, embedded);
      const { units: held, room: placed } = embedded;
      const sealed = this.#sealed(table, left);
      out.push({
        table,
        rowId,
        unit: "",
        ...(typeof room === "string" ? { room } : {}),
        cells: [...cells],
        ...(sealed.length === 0 ? {} : { sealed }),
        ...(held.length === 0 ? {} : { units: [...held] }),
        ...(placed === undefined ? {} : { placed }),
      });
    }
    return out;
  }

  /** {@link Audience} */
  #sealed(table: string, row: GenericDocument | undefined): SealedHandle[] {
    const fields = this.installation.sealed.get(table);
    if (row === undefined || fields === undefined) return [];
    const sealed: SealedHandle[] = [];
    for (const [field, value] of Object.entries(row)) {
      const declared = value instanceof ArrayBuffer ? fields.get(field) : undefined;
      if (declared === undefined || !(value instanceof ArrayBuffer)) continue;
      const handle = Recorder.#sender(value);
      const { table: owner, audience } = declared;
      if (handle !== undefined) sealed.push({ field, audience, table: owner, handle });
    }
    return sealed;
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

  /** {@link Audience}, {@link Stated} */
  async #plain(
    table: string,
    value: Record<string, unknown>,
    current: GenericDocument | null,
  ): Promise<Map<string, Taken | undefined>> {
    const checks = new Map<string, Taken | undefined>();
    for (const sealed of this.installation.sealed.get(table)?.values() ?? []) {
      const named = Object.hasOwn(value, sealed.field);
      const moved = Object.hasOwn(value, sealed.audience);
      if (!named && !moved) continue;

      const staged =
        typeof current?._id === "string"
          ? this.ledger.staged(table, current._id, sealed.field)
          : undefined;
      const held = named ? value[sealed.field] : (staged ?? current?.[sealed.field]);
      if (held === undefined || held === null || held instanceof ArrayBuffer) {
        checks.set(sealed.field, undefined);
        continue;
      }
      const row = moved ? value[sealed.audience] : current?.[sealed.audience];
      const id = typeof row === "string" ? this.real.normalizeId(sealed.table, row) : null;
      const enveloped =
        Capture.filed(sealed.validator) && typeof held === "string"
          ? (
              await this.ask.runQuery(this.installation.component.protocol.seals, {
                storageIds: [held],
              })
            ).some((seal) => seal !== "plain")
          : false;
      checks.set(
        sealed.field,
        await this.audience(
          sealed.table,
          id,
          !enveloped,
          enveloped
            ? `${table}.${sealed.field} names a sealed file in a keyless audience: only a plain file is named there.`
            : `${table}.${sealed.field} holds a plain value in a keyed audience: only a keyless audience's sealed field is plain.`,
        ),
      );
    }
    return checks;
  }

  /** {@link Assigned} */
  async #named(table: string, field: string, value: ConvexValue): Promise<ConvexValue> {
    const kind = HeldKind.decode(this.installation.kinds.get(table)?.get(field));
    return kind === undefined ? value : await Field.named(kind, value);
  }

  async patch(...address: Address<PatchValue<GenericDocument>>): Promise<void> {
    await this.#addressed("patch", address, (table, id, value) => this.#patch(table, id, value));
  }

  /** {@link Nested} */
  #row(table: string | undefined, id: GenericId<string>): Pointed {
    return {
      table,
      id,
      read: () => (table === undefined ? this.real.get(id) : this.real.get(table, id)),
    };
  }

  /** {@link Nested} */
  async join(): Promise<void> {
    for (const [table, , id] of this.#unread.entries())
      if (!this.pointed(table, id)) await this.point(table, id);
    this.#unread.clear();
  }

  async #patch(
    table: string,
    id: GenericId<string>,
    value: PatchValue<GenericDocument>,
  ): Promise<void> {
    const current = await this.row(table, id);
    const checks = await this.#plain(table, value, current);
    const merged = this.merging(table, value, false, current);
    const declared = this.installation.mergeFields.get(table);
    const presence = this.#presence(table, value, false, current);
    const stored = Embedded.decode(current);
    const stray = this.installation.stray(table, current ?? undefined, stored);
    if (
      stray === undefined &&
      presence.size === 0 &&
      Object.keys(value).every(
        (field) => declared?.has(field) === true && !Capture.veils(value, current, field),
      )
    ) {
      if (current === null) throw mistaken(`Update on nonexistent document ID ${id}`);
      this.check(table, id, checks);
      this.merge(table, id, merged);
      this.ledger.track(table, id, false);
      if (!this.ledger.inserted(id)) this.#unread.set(table, id, id);
      return;
    }
    const plain = this.plainValue(table, value, current);
    const written = this.celled(table, id, Object.keys(plain), stored);
    this.#keep(
      plain,
      value,
      current,
      (field) => Object.hasOwn(plain, root(field)),
      Object.keys(plain).filter((top) => declared?.has(top) === true),
    );
    for (const [field, held] of presence) assignField(plain, field, held);
    const patched: GenericDocument = { ...current };
    for (const [field, held] of Object.entries(plain))
      if (held === undefined) delete patched[field];
      else patched[field] = held;
    const kept = patched[EMBEDDED] === current?.[EMBEDDED];
    const embedded = kept ? stored : Embedded.decode(patched);
    const walk = this.installation.walks.get(table);
    const filed =
      current === null ||
      (kept &&
        stray === undefined &&
        (walk === undefined || !Object.keys(plain).some((field) => walk.names(field))))
        ? undefined
        : await this.#referenced(table, current, patched, embedded, Object.keys(plain));
    const refiled = filed === undefined ? undefined : decodeValue(filed.value);
    if (filed !== undefined) {
      plain[EMBEDDED] = refiled;
      if (refiled === undefined) delete patched[EMBEDDED];
      else patched[EMBEDDED] = refiled;
    }
    const changed = this.differs(table, id, current, patched, Object.keys(plain));
    const placed = this.placement(table, id, patched, filed ?? embedded, written);
    if (placed !== undefined) {
      plain[EMBEDDED] = placed;
      patched[EMBEDDED] = placed;
    }
    if (this.#owed !== undefined) {
      bounded(
        patched,
        id.length,
        new Set(Object.keys(current ?? {}).filter((field) => !Object.hasOwn(plain, field))),
      );
    }
    await this.#write(table, id, plain, { current, patched });
    this.#rewritten(table, id, {
      current,
      next: patched,
      checks,
      merged,
      presence,
      written,
      changed,
      filed,
    });
  }

  /** {@link NoLoss} */
  #rewritten(table: string, id: string, rewrite: Rewrite): void {
    const { current, next, filed } = rewrite;
    this.check(table, id, rewrite.checks);
    this.merge(table, id, rewrite.merged);
    this.ledger.track(table, id, true, rewrite.changed);
    this.cell(table, id, rewrite.written);
    this.#rewrote(table, id);
    this.unkeyed(table, id, current, rewrite.presence);
    this.move(table, id, current, next);
    if (filed !== undefined) this.#refile(table, id, decodeValue(filed.value));
    this.wrote(table, id, current === null ? undefined : next);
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
    const stray = this.installation.stray(table, current, was);
    const walk = this.installation.walks.get(table);
    const audience = this.installation.audiences[table];
    if (written !== undefined && was === embedded && stray === undefined) {
      let own = true;
      for (const field of written)
        if (field === audience || walk?.names(field) === true)
          own &&= await this.lineages.own(table, field, next[field], current[field], was);
      if (own) {
        const [left, entered] = audience === undefined ? [] : [current[audience], next[audience]];
        if (typeof left !== "string" || typeof entered !== "string" || left === entered)
          return undefined;
        const owner = walk?.table(audience ?? "");
        const kept = [...was.pairs].filter(({ id }) => id !== left);
        if (owner !== undefined) kept.push({ table: owner, id: entered, lineage: entered });
        return embedded.filed(embedded.lineage, Pairs.encode(kept));
      }
    }
    const standing = new Map(walk?.references(current).map(({ path, id }) => [path, id]));
    const pairs = await this.lineages.refs(table, next, (path, id) =>
      id === stray || standing.get(path) !== id ? undefined : (was.paired(id) ?? id),
    );
    if (pairs.same(embedded.pairs)) return undefined;
    return embedded.filed(embedded.lineage, pairs);
  }

  #keep(
    plain: Record<string, unknown>,
    value: Record<string, unknown>,
    current: GenericDocument | null,
    named: (field: string) => boolean,
    fields: Iterable<string>,
  ): void {
    if (current === null) return;
    if (named(EMBEDDED))
      if (Object.hasOwn(current, EMBEDDED)) plain[EMBEDDED] = current[EMBEDDED];
      else Reflect.deleteProperty(plain, EMBEDDED);
    for (const field of fields) {
      if (!named(field) || Capture.veils(value, current, field)) continue;
      const held = fieldValue(current, field);
      if (held !== undefined) assignField(plain, field, held);
    }
  }

  async replace(...address: Address<GenericDocument>): Promise<void> {
    await this.#addressed("replace", address, (table, id, value) =>
      this.#replace(table, id, value),
    );
  }

  async #replace(table: string, id: GenericId<string>, value: GenericDocument): Promise<void> {
    const current = await this.row(table, id);
    const next: GenericDocument = this.plainValue(table, value, current);
    const checks = await this.#plain(table, value, null);
    const merged = this.merging(table, value, true, current);
    const stored = Embedded.decode(current);
    const written = this.celled(table, id, Object.keys(next), stored);
    const presence = this.#presence(table, value, true, current);
    this.#keep(
      next,
      value,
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
    const stamped =
      current === null ? next : { ...next, _id: current._id, _creationTime: current._creationTime };
    const changed = this.differs(table, id, current, stamped);
    const placed = this.placement(table, id, next, filed ?? embedded, written);
    if (placed !== undefined) {
      next[EMBEDDED] = placed;
      stamped[EMBEDDED] = placed;
    }
    await this.writes.replace(table, id, next).catch((error: unknown) => {
      throw limited(error);
    });
    this.undefer(table, id);
    this.replaced.set(table, id, true);
    this.#rewritten(table, id, {
      current,
      next: stamped,
      checks,
      merged,
      presence,
      written,
      changed,
      filed,
    });
  }

  async delete(
    ...address: [id: GenericId<string>] | [table: string, id: GenericId<string>]
  ): Promise<void> {
    const [table, id] = address.length === 2 ? address : this.located(address[0]);
    await this.turn.write(() => this.#delete(table, id), true, this.#row(table, id));
  }

  async #delete(table: string | undefined, id: GenericId<string>): Promise<void> {
    if (table === undefined) return await this.writes.delete(id);
    if (this.hosts(table)) return await this.writes.delete(table, id);
    this.ledger.track(table, id, true);
    this.ledger.drop(table, id);
    this.undefer(table, id);
    this.#rewrote(table, id);
    /** {@link Gone} */
    const audience = this.installation.audienced.has(table)
      ? await this.lineages.lineage(table, id)
      : undefined;
    await this.writes.delete(table, id);
    this.ledger.track(table, id, true);
    this.ledger.drop(table, id);
    this.undefer(table, id);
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
    const rows: Written = new Rows();
    const compared = new Cells<Compared>();
    for (const { table, rowId, field, value, compared: known } of writes) {
      const id = this.real.normalizeId(table, rowId);
      if (id === null) continue;
      this.stored.add(table, id, field);
      fieldsOf(rows, table, id).set(field, value);
      if (known === undefined) compared.delete(table, id, field);
      else compared.set(table, id, field, known);
    }
    await this.#put(rows, false, compared);
  }

  async #put(
    rows: Written,
    holding: boolean,
    compared: Cells<Compared> = new Cells(),
  ): Promise<number> {
    const located = [...rows.entries()].map(([table, id, fields]) => ({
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
      const held = this.before.get(table, id) ?? new Map<string, ConvexValue | undefined>();
      if (holding) this.before.set(table, id, held);
      const moved = await this.#moved(table, id, current, fields, compared);
      if (holding) {
        for (const field of fields.keys())
          if (!held.has(field)) held.set(field, fieldValue(current, field));
        if (moved?.filed !== undefined && !held.has(EMBEDDED))
          held.set(EMBEDDED, fieldValue(current, EMBEDDED));
      }
      if (moved === undefined) continue;
      const { stored, tops, filed } = moved;
      if (this.#owed !== undefined) bounded(stored, id.length);
      await this.#write(table, id, Object.fromEntries([...tops].map((top) => [top, stored[top]])), {
        current,
        patched: stored,
      });
      if (filed !== undefined) this.#refile(table, id, filed.value);
      this.wrote(table, id, stored);
      put++;
    }
    return put;
  }

  /** {@link Seated}, {@link Inline} */
  async #moved(
    table: string,
    id: GenericId<string>,
    current: GenericDocument,
    fields: ReadonlyMap<string, unknown>,
    compared: Cells<Compared>,
  ): Promise<
    | {
        readonly stored: GenericDocument;
        readonly tops: ReadonlySet<string>;
        readonly filed: { readonly value: ConvexValue | undefined } | undefined;
      }
    | undefined
  > {
    const stored: GenericDocument = { ...current };
    const tops = new Set<string>();
    for (const [field, value] of fields) {
      const before = fieldValue(current, field);
      const known = compared.get(table, id, field);
      if (
        known !== undefined && known.held === before
          ? known.unmoved
          : Value.equal(before ?? null, value ?? null)
      )
        continue;
      assignField(stored, field, value === undefined ? DELETE_FIELD : value);
      tops.add(root(field));
    }
    if (tops.size === 0) return undefined;
    const referenced = await this.#referenced(table, current, stored, Embedded.decode(stored));
    if (referenced === undefined) return { stored, tops, filed: undefined };
    const filed = { value: decodeValue(referenced.value) };
    assignField(stored, EMBEDDED, filed.value ?? DELETE_FIELD);
    tops.add(EMBEDDED);
    return { stored, tops, filed };
  }

  /** docs/spec/runtime/limits/transactions.yaml, Ranged */
  async due(writes: readonly Render[]): Promise<Rows<GenericDocument>> {
    const rows: Written = new Rows();
    for (const { table, rowId, field, value } of writes)
      fieldsOf(rows, table, rowId).set(field, value);
    const out = new Rows<GenericDocument>();
    for (const [table, rowId, fields] of rows.entries()) {
      const id = this.real.normalizeId(table, rowId);
      const current = id === null ? null : await this.row(table, id);
      if (id === null || current === null) continue;
      const moved = await this.#moved(table, id, current, fields, new Cells());
      if (moved !== undefined) out.set(table, rowId, moved.stored);
    }
    return out;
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
    const rows: Written = new Rows();
    for (const { table, rowId, field, value } of views)
      fieldsOf(rows, table, rowId).set(field, value);
    for (const { table, id, fields } of this.ledger.unseated(inserted))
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
    for (const [table, id] of rows.entries()) this.ledger.seated(table, id);
    return await this.#put(rows, true);
  }

  /** {@link Seated}, {@link Born} */
  async unseat(): Promise<number> {
    const rows: Written = new Rows();
    for (const [table, rowId, fields] of this.before.entries()) {
      if (this.ledger.inserted(rowId)) continue;
      for (const [field, value] of fields) {
        if (!this.stored.has(table, rowId, field) && !this.departed.has(table, rowId, field))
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
  get owing(): Owed[] {
    return [...(this.#owed?.entries() ?? [])].map(([, , owed]) => owed);
  }

  /** {@link Seated} */
  get unwritten(): Partial<Usage> {
    return Recorder.unwritten(this.owing);
  }

  static unwritten(this: void, owed: Iterable<Pick<Owed, "bytes">>): Partial<Usage> {
    let documentsWritten = 0;
    let bytesWritten = 0;
    for (const { bytes } of owed) {
      documentsWritten += 1;
      bytesWritten += bytes;
    }
    return { documentsWritten, bytesWritten };
  }

  /** {@link Inline} */
  #refile(table: string, id: string, embedded: ConvexValue | undefined): void {
    this.#refiled.set(table, id, Embedded.decode({ [EMBEDDED]: embedded }).pairs.bytes);
  }

  /** {@link Inline} */
  refiling(refiled: Refiled): void {
    for (const { table, rowId, pairs } of refiled) this.#refiled.set(table, rowId, pairs);
  }

  /** {@link Inline} */
  refiled(): Refiled {
    return [...this.#refiled.entries()].map(([table, rowId, pairs]) => ({ table, rowId, pairs }));
  }

  /** {@link Seated} */
  defer(): void {
    this.#owed ??= new Rows();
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
    const held = this.#owed.get(table, id);
    const owed = { ...held?.plain, ...plain };
    // docs/spec/principles.yaml, Convex
    if (!this.#admitted(table, plain, patched)) {
      await this.writes.patch(id, owed).catch((error: unknown) => {
        throw limited(error);
      });
      this.#owed.delete(table, id);
      return;
    }
    this.#owed.set(table, id, {
      table,
      id,
      plain: owed,
      bytes: DocumentSize.value(patched),
      stood: held?.stood ?? (current === null ? 0 : DocumentSize.value(current)),
    });
  }

  /** docs/spec/principles.yaml, Convex */
  #admitted(table: string, plain: object, patched: GenericDocument): boolean {
    const document = this.installation.document(table);
    if (document === undefined) return true;
    const { _id, _creationTime, [EMBEDDED]: _reserved, ...fields } = patched;
    let value: Record<string, unknown> = fields;
    let validator = document;
    if (document.type === "object") {
      const collaborative = this.installation.mergeFields.get(table);
      const set = Object.keys(plain).filter(
        (name) => name !== EMBEDDED && collaborative?.has(name) !== true,
      );
      value = Object.fromEntries(
        set.flatMap((name) => (fields[name] === undefined ? [] : [[name, fields[name]]])),
      );
      validator = {
        type: "object",
        value: Object.fromEntries(
          set.flatMap((name) => {
            const declared = document.value[name];
            return declared === undefined ? [] : [[name, declared]];
          }),
        ),
      };
    }
    try {
      validateJson(value, validator, worded.document(table), this);
      return true;
    } catch {
      return false;
    }
  }

  /** docs/spec/sync/push.yaml, Refused */
  override get stands(): boolean {
    return this.standing?.stands === true;
  }

  /** docs/spec/sync/push.yaml, Refused */
  protected override async point(
    table: string,
    id: GenericId<string>,
  ): Promise<GenericDocument | null> {
    const row = await super.point(table, id);
    return row === null ? null : (this.standing?.over(table, id, row) ?? row);
  }

  /** {@link Seated} */
  async flush(): Promise<void> {
    await this.standing?.flush(this.writes);
    const owed = this.#owed;
    if (owed === undefined) return;
    for (const [table, , { id, plain }] of owed.entries()) {
      await this.writes.patch(id, plain);
      owed.delete(table, id);
    }
  }

  /** {@link Seated} */
  release(): Owed[] {
    const owed = this.owing;
    this.#owed = undefined;
    return owed;
  }

  /** {@link Deployment}, {@link Located} */
  private located(id: GenericId<string>): [table: string | undefined, id: GenericId<string>] {
    if (!Capture.spelled(id)) return [undefined, id];
    const [table, known] = this.lineages.address(id, this.installation.addressed);
    if (table !== undefined && known !== undefined) return [table, known];
    if (TableNumber.decode(id) !== undefined) return [undefined, id];
    throw hostedError(
      "EMBEDDED_INVALID_ARGUMENT",
      "Unable to resolve the table for an unqualified document ID.",
    );
  }

  /** {@link Owned} {@link Serial} */
  private write<V extends PatchValue<GenericDocument>>(
    address: Address<V>,
    absent: "dropped" | "kept",
  ): [table: string | undefined, id: GenericId<string>, value: V] | undefined {
    const [table, id, given] = address.length === 2 ? [undefined, ...address] : address;
    if (given === undefined || !Capture.spelled(id)) return undefined;
    const value = copied(given, absent, "hosted");
    if (record(value) === undefined) return undefined;
    return table === undefined ? [...this.located(id), value] : [table, id, value];
  }

  /** {@link Deployment}, {@link Located} */
  async #addressed<V extends PatchValue<GenericDocument>>(
    method: "patch" | "replace",
    address: Address<V>,
    write: (table: string, id: GenericId<string>, value: V) => Promise<void>,
  ): Promise<void> {
    const written = this.write(address, method === "patch" ? "kept" : "dropped");
    if (written === undefined) return await this.#refused(method, address);
    const [table, id, value] = written;
    const claimed = this.#claimed(table, value);
    if (table !== undefined && this.installation.replicated.has(table)) delete value[EMBEDDED];
    await this.turn.write(
      async () => {
        if (claimed !== undefined) {
          const current = await this.joined(claimed.table, id);
          if (current !== null)
            throw this.#reserved(claimed, method === "patch" ? current : undefined);
        }
        if (table !== undefined && !this.hosts(table)) return await write(table, id, value);
        const hosted = table === undefined ? [id, value] : [table, id, value];
        await Reflect.apply(this.writes[method], this.writes, hosted);
      },
      method === "replace",
      this.#row(table, id),
    );
  }

  /** {@link Located} */
  async #refused(
    method: "insert" | "patch" | "replace",
    address: readonly unknown[],
  ): Promise<never> {
    await this.turn.write(() => Reflect.apply(this.writes[method], this.writes, address));
    throw hostedError("EMBEDDED_INVARIANT", `Convex took a ${method} it refuses.`);
  }

  /** {@link Removed} */
  #presence(
    table: string,
    value: PatchValue<GenericDocument>,
    whole: boolean,
    current: GenericDocument | null,
  ): ReadonlyMap<string, ConvexValue | undefined> {
    let out: Map<string, ConvexValue | undefined> | undefined;
    const kinds = this.installation.kinds.get(table);
    for (const field of whole ? (kinds?.keys() ?? []) : Object.keys(value)) {
      const kind = HeldKind.decode(kinds?.get(field));
      if (kind === undefined) continue;
      const written = Object.hasOwn(value, field) ? value[field] : undefined;
      const held = current !== null && Object.hasOwn(current, field) ? current[field] : undefined;
      if (written === undefined) {
        if ((whole || Object.hasOwn(value, field)) && held !== undefined)
          (out ??= new Map()).set(field, undefined);
      } else if (held === undefined && equalValues(written, emptyValue(kind) ?? null))
        (out ??= new Map()).set(field, written);
    }
    return out ?? UNCHANGED;
  }

  private plainValue<T extends PatchValue<GenericDocument>>(
    table: string,
    value: T,
    current: GenericDocument | null,
  ): T {
    const fields = this.installation.mergeFields.get(table);
    if (!fields || fields.size === 0) return value;
    const plain: T = { ...value };
    for (const field of Object.keys(value))
      if (fields.has(field) && !Capture.veils(value, current, field))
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
