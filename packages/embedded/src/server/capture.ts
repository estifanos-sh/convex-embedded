import { EmbeddedError, hostedError, hostedFailure, inadmissible } from "../lib/error";
import type { GenericId, Value as ConvexValue } from "convex/values";
import type {
  GenericDataModel,
  GenericDatabaseReader,
  GenericDatabaseWriter,
  GenericDocument,
  GenericQueryCtx,
  PaginationResult,
} from "convex/server";

import { ensureReplicatedTable } from "../schema/define";
import { fieldValue } from "../schema/field";
import { EMBEDDED, Embedded, type Unit, type Written as Placed } from "../schema/embedded";
import { root } from "../schema/disclosure";
import { ProjectedQuery } from "./hosted";
import { DocumentSize } from "../lib/size";
import { decodeValue } from "../runtime/context/values";
import { Pointer } from "../lib/pointer";
import { TableNumber } from "../lib/table";
import { Lineages } from "./lineage";
import { Lineage } from "../component/sequenced/lineage";
import { Reads } from "./reads";
import { Watched } from "./watched";
import type { Bases } from "./bases";
import type { Added, Gone } from "../../../../docs/spec/sync/keys.yaml";
import type { Installation } from "./installation";
import type { Boundary, Measured, Minted, QueryRow, Start } from "./query";
import { Bounds, type Keyring } from "./bounds";
import { Ledger } from "./ledger";
import type { Change, Digests } from "./digests";
import type { Root, Seat } from "./batch";
import { Folds } from "./folds";
import { digest } from "../component/chunked/version";
import { Field } from "../component/chunked/field";
import { Meter } from "../component/meter";
import { UnitRow } from "../component/unitrow";
import { LIMITS } from "../lib/limits";
import { Value } from "../client/value";
import { type Kind, emptyValue } from "../sequence/schema";
import { equalValues, valueObject } from "../sequence/values";
import { HeldKind } from "./held";
import { disclosedOf } from "./settles";
import { Veiled } from "./veiled";
import { Turn } from "./turn";
import { Budget } from "./budget";
import type { Usage } from "../lib/limit";
import type { Views } from "./views";
import type {
  Born,
  Collected,
  Faithful,
  Hold,
  Hosted,
  Inserted,
  Prepared,
  Reads as Needed,
  Removed,
  Rendered,
  Snapshot,
} from "../../../../docs/spec/fields/log.yaml";
import type {
  Absent,
  Accessors,
  Capability,
  Returned,
} from "../../../../docs/spec/fields/disclosure.yaml";
import type { Ranked, Superseded as SupersededLaw } from "../../../../docs/spec/sync/peers.yaml";
import type { Assigned } from "../../../../docs/spec/fields/merge.yaml";
import type { Inline } from "../../../../docs/spec/fields/lineage.yaml";
import type { Audience, Rooted, Stated } from "../../../../docs/spec/fields/sealed.yaml";
import type { Written } from "../../../../docs/spec/mutations/settlement.yaml";
import type { Answered } from "../../../../docs/spec/sync/push.yaml";
import type { Deployment, Owned } from "../../../../docs/spec/mutations/replay.yaml";
import type { Seated } from "../../../../docs/spec/mutations/nested.yaml";
import type { Grown, Single } from "../../../../docs/spec/queries/pagination.yaml";
import type { Patch } from "../../../../docs/spec/mutations/revisions.yaml";
import type { Stands } from "./stands";
import type { Miss } from "./missed";
import type { Document, Shortest } from "../../../../docs/spec/runtime/limits/documents.yaml";
import type { Versioned } from "../../../../docs/spec/runtime/schema.yaml";
import type { Page } from "../../../../docs/spec/runtime/limits/transactions.yaml";

export type HostedReader = GenericDatabaseReader<GenericDataModel>;
export type HostedWriter = GenericDatabaseWriter<GenericDataModel>;
export type PatchValue<T> = { [P in keyof T]?: undefined extends T[P] ? T[P] | undefined : T[P] };

type Address<V> =
  | [id: GenericId<string>, value: V]
  | [table: string, id: GenericId<string>, value: V];

export interface Owed {
  readonly table: string;
  readonly id: GenericId<string>;
  readonly plain: PatchValue<GenericDocument>;
  readonly bytes: number;
}

export function memberKey(table: string, rowId: string): string {
  return `${table}\u0000${rowId}`;
}

export function memberOf(key: string): { table: string; rowId: string } {
  const [table = "", rowId = ""] = key.split("\u0000");
  return { table, rowId };
}

/** {@link Rendered} */
/** {@link Rooted} */
interface Deferred {
  readonly table: string;
  readonly row: string;
  readonly refuse: readonly Root["rooted"][];
  readonly message: string;
}

export class Capture implements HostedWriter {
  private readonly real: HostedReader;
  /** {@link Stated} */
  readonly #ask: Pick<GenericQueryCtx<GenericDataModel>, "runQuery">;
  private readonly tables: ReadonlySet<string>;
  /** {@link Deployment} */
  readonly #hosted: ReadonlySet<string>;
  readonly ledger = new Ledger(async (table, id, field) => {
    const row = await this.known(table, id);
    return (row === null ? undefined : fieldValue(row, field)) ?? null;
  });
  readonly #heads = new Map<string, Map<string, ConvexValue>>();
  /** {@link Seated} */
  readonly #forgotten = new Set<string>();
  /** {@link Seated} */
  readonly #lifted = new Set<string>();
  /** {@link Born} */
  readonly #born = new Set<string>();
  #stands: { readonly stands: Stands; readonly rows: ReadonlySet<string> } | undefined;
  /** {@link Needed} */
  #need: { readonly tables: ReadonlySet<string>; readonly rows: ReadonlySet<string> } | undefined;
  readonly #missed = new Map<string, Miss>();
  /** {@link Seated} */
  readonly #before = new Map<string, Map<string, ConvexValue | undefined>>();
  /** {@link Removed} */
  readonly #keyed = new Map<string, Map<string, ConvexValue | undefined>>();
  readonly #stored = new Set<string>();
  /** {@link Seated} */
  readonly #left = new Set<string>();
  readonly #digests = new Map<string, { readonly value: unknown; readonly digest: string }>();
  /** {@link Collected}, {@link Gone} */
  readonly dropped: { table: string; rowId: string; fields: string[] }[] = [];
  private readonly nested = new Map<string, QueryRow>();
  /** {@link Hold} */
  readonly #handed = new Set<string>();
  /** {@link Hold} */
  readonly #transaction = new Set<string>();
  readonly #members = new Map<string, QueryRow>();
  /** {@link Written} */
  readonly #read = new Set<string>();
  /** {@link Written} */
  readonly #replaced = new Set<string>();
  /** {@link Ranked} */
  readonly #cells = new Map<
    string,
    { cells: Set<string>; held: readonly unknown[]; found: readonly Unit[] }
  >();
  /** {@link Ranked} */
  #placing = false;
  /** {@link SupersededLaw} */
  readonly #watched = new Watched();
  /** {@link Patch} */
  readonly #restoring = new Set<string>();
  /** {@link Patch} */
  readonly #restores = new Set<string>();
  /** {@link Added} */
  #moved = false;
  /** {@link Accessors} */
  readonly #touched = new Map<string, Set<string>>();
  #sealed = false;
  readonly #rows = new Map<string, GenericDocument | null>();
  /** {@link Answered} */
  readonly #inserted = new Map<string, GenericDocument>();
  /** {@link Rooted} */
  readonly #admitted = new Map<GenericId<string>, string>();
  /** {@link Rooted} */
  #deferred: Map<string, Deferred> | undefined;
  /** {@link Rooted} */
  readonly #roots = new Map<
    string,
    { table: string; row: string; rooted: Root["rooted"] | Promise<Root["rooted"]> }
  >();
  readonly #snapshot = new Set<string>();
  readonly lineages: Lineages;
  readonly reads: Reads | undefined;
  /** {@link Page} */
  paged = { documentsRead: 0, bytesRead: 0, databaseQueries: 0 };
  #seek:
    | { kind: "idle" }
    | { kind: "asked"; boundary: Boundary }
    | { kind: "started"; start: Start };
  #measure:
    | { kind: "idle" }
    | { kind: "asked"; boundary: Boundary }
    | { kind: "measured"; measured: Measured };
  /** {@link Grown} */
  readonly room: number | undefined;
  readonly tails: boolean;
  bounds: Bounds;
  minted: Minted[] = [];
  /** {@link Single} */
  #journaled = false;

  seek(): Boundary | undefined {
    if (this.#seek.kind !== "asked") return undefined;
    const { boundary } = this.#seek;
    this.#seek = { kind: "idle" };
    return boundary;
  }

  start(start: Start): void {
    this.#seek = { kind: "started", start };
  }

  get started(): Start | undefined {
    return this.#seek.kind === "started" ? this.#seek.start : undefined;
  }

  measure(): Boundary | undefined {
    if (this.#measure.kind !== "asked") return undefined;
    const { boundary } = this.#measure;
    this.#measure = { kind: "idle" };
    return boundary;
  }

  count(measured: Measured): void {
    this.#measure = { kind: "measured", measured };
  }

  get measured(): Measured | undefined {
    return this.#measure.kind === "measured" ? this.#measure.measured : undefined;
  }

  journal(): void {
    this.#journaled = true;
  }

  get journaled(): boolean {
    return this.#journaled;
  }

  #paged = false;
  readonly meter: Meter;
  readonly turn = new Turn(this);
  /** {@link Seated} */
  #owed: Map<string, Owed> | undefined;
  constructor(
    ctx: Pick<GenericQueryCtx<GenericDataModel>, "db" | "runQuery" | "meta">,
    private readonly installation: Installation,
    private readonly source: Bases | undefined,
    private readonly writes?: HostedWriter,
    paging = false,
    keys?: Keyring,
    readonly views?: Views,
    asked: {
      boundary?: Boundary;
      measure?: Boundary;
      room?: number;
      tails: boolean;
    } = { tails: false },
  ) {
    this.#seek =
      asked.boundary === undefined ? { kind: "idle" } : { kind: "asked", boundary: asked.boundary };
    this.#measure =
      asked.measure === undefined ? { kind: "idle" } : { kind: "asked", boundary: asked.measure };
    this.room = asked.room;
    this.tails = asked.tails;
    this.real = ctx.db;
    this.#ask = ctx;
    this.meter = new Meter(ctx);
    this.bounds = new Bounds(ctx, installation.component.rows.span, keys);
    this.lineages = new Lineages(ctx, installation, {
      get: async (table, id) => await this.row(table, id),
    });
    this.tables = new Set([...installation.tableNames, ...installation.remoteTables]);
    this.#hosted = new Set(writes === undefined ? [] : installation.remoteTables);
    this.reads = paging && writes === undefined ? new Reads(installation.indexes) : undefined;
  }

  async walk(table: string): Promise<Budget> {
    const fields = [...(this.installation.mergeFields.get(table)?.keys() ?? [])];
    return await Budget.open(this.meter, this.room, fields, this.tails);
  }

  get placements(): Installation["placements"] {
    return this.installation.placements;
  }

  get system(): HostedReader["system"] {
    return this.real.system;
  }

  get vars(): HostedWriter["vars"] {
    return this.writer().vars;
  }

  holds(table: string, id: string): boolean {
    return this.lineages.holds(table, id);
  }

  normalizeId<T extends string>(table: T, id: string): GenericId<T> | null {
    return this.real.normalizeId(table, id);
  }

  async get(
    ...address: [id: GenericId<string>] | [table: string, id: GenericId<string>]
  ): Promise<GenericDocument | null> {
    const [table, id] =
      address.length === 2 ? address : this.lineages.address(address[0], this.tables);
    if (table === undefined || id === undefined) return null;
    if (this.#hosted.has(table)) return await this.turn.after(() => this.real.get(table, id));
    ensureReplicatedTable(this.installation.tableNames, table);
    return await this.turn.after(async () => await this.#held(table, await this.row(table, id)));
  }

  query(table: string): ProjectedQuery | ReturnType<HostedReader["query"]> {
    if (this.#hosted.has(table)) return this.real.query(table);
    ensureReplicatedTable(this.installation.tableNames, table);
    return new ProjectedQuery(this, table, {
      kind: "initial",
      inner: this.real.query(table),
      make: () => this.real.query(table),
    });
  }

  /** {@link Shortest} */
  private idLength(table: string, shortest: number): number {
    const longest = shortest - LIMITS.shortestId + LIMITS.longestId;
    if (DocumentSize.refusal(shortest) !== undefined || DocumentSize.refusal(longest) === undefined)
      return LIMITS.shortestId;
    const number = this.lineages.number(table);
    return number === undefined ? LIMITS.shortestId : new TableNumber(number).length;
  }

  async insert<T extends string>(table: T, handed: GenericDocument): Promise<GenericId<T>> {
    if (this.#hosted.has(table))
      return await this.turn.after(() => this.writer().insert(table, handed));
    ensureReplicatedTable(this.installation.tableNames, table);
    const declared = this.installation.mergeFields.get(table);
    const value = Capture.#bare(owned(handed));
    if (declared !== undefined)
      for (const field of declared.keys()) {
        const held = fieldValue(value, field);
        if (held !== undefined && Veiled.decode(held) === undefined)
          assignField(value, field, await this.#named(table, field, held));
      }
    /** {@link Inline} */
    const lineage = this.lineages.minted(table, this.ledger.next(table));
    const filed = decodeValue(
      new Embedded({}, [], lineage, await this.lineages.refs(table, value)).value,
    );
    const written = filed === undefined ? value : { ...value, [EMBEDDED]: filed };
    bounded(written, (shortest) => this.idLength(table, shortest));
    const id = await this.turn.after(() => this.writer().insert(table, written));
    await this.#plain(table, value, null, id);
    if (lineage !== undefined) this.lineages.filed(table, id, lineage);
    this.#inserted.set(id, written);
    this.#cell(table, id, Object.keys(value), null);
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
        this.#deferred?.delete(key);
        continue;
      }
      const row = moved ? value[sealed.audience] : current?.[sealed.audience];
      const id = typeof row === "string" ? this.real.normalizeId(sealed.table, row) : null;
      const enveloped =
        Capture.#filed(sealed.validator) && typeof held === "string"
          ? (
              await this.#ask.runQuery(this.installation.component.protocol.sealed, {
                storageIds: [held],
              })
            ).length > 0
          : false;
      await this.#audience(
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

  /** {@link Rooted} */
  async #audience(
    key: string,
    table: string,
    id: GenericId<string> | null,
    keyless: boolean,
    message: string,
  ): Promise<void> {
    const refuse: Root["rooted"][] = keyless ? ["keyed", "unrooted"] : ["keyless"];
    if (
      id !== null &&
      this.installation.placements.keyed[table] !== undefined &&
      !this.ledger.inserted(id) &&
      this.#deferred !== undefined
    ) {
      this.#deferred.set(key, {
        table,
        row: await this.lineages.lineage(table, id),
        refuse,
        message,
      });
      return;
    }
    if ((id !== null && (await this.keyless(table, id))) !== keyless)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", message);
  }

  /** {@link Rooted} */
  async argued(table: string, id: GenericId<string> | null, message: string): Promise<void> {
    if (id === null || !(await this.stated(table, id)))
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", message);
    await this.#audience(`${memberKey(table, id)}\u0000`, table, id, true, message);
  }

  /** {@link Rooted} */
  deferRoots(): void {
    this.#deferred = new Map();
  }

  /** {@link Rooted} */
  cross(): Deferred[] {
    const deferred = [...(this.#deferred?.values() ?? [])];
    this.#deferred = undefined;
    return deferred;
  }

  /** {@link Rooted} */
  #forget(table: string, rowId: string): void {
    const prefix = `${memberKey(table, rowId)}\u0000`;
    for (const key of this.#deferred?.keys() ?? [])
      if (key.startsWith(prefix)) this.#deferred?.delete(key);
  }

  /** {@link Rooted} */
  async audited(): Promise<void> {
    for (const { table, row, refuse, message } of this.#deferred?.values() ?? [])
      if (refuse.includes(await this.#rooting(table, row)))
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", message);
  }

  /** {@link Rooted} */
  async keyless(table: string, id: GenericId<string>): Promise<boolean> {
    if (this.installation.placements.keyed[table] === undefined) return false;
    if (!this.ledger.inserted(id))
      return (await this.#rooting(table, await this.lineages.lineage(table, id))) === "keyless";
    const admitted = await this.stated(table, id, this.#inserted.get(id));
    if (admitted) this.#admitted.set(id, table);
    return admitted;
  }

  /** {@link Rooted} */
  async #rooting(table: string, row: string): Promise<Root["rooted"]> {
    const key = memberKey(table, row);
    const held = this.#roots.get(key);
    if (held !== undefined) return await held.rooted;
    const asked = this.#ask.runQuery(this.installation.component.keyrings.rooted, { table, row });
    this.#roots.set(key, { table, row, rooted: asked });
    const rooted = await asked;
    this.#roots.set(key, { table, row, rooted });
    return rooted;
  }

  /** {@link Rooted} */
  rooting(roots: readonly Root[]): void {
    for (const root of roots) this.#roots.set(memberKey(root.table, root.row), root);
  }

  /** {@link Rooted} */
  async stated(table: string, id: GenericId<string>, inserted?: GenericDocument): Promise<boolean> {
    const keyed = this.installation.placements.keyed[table];
    if (keyed === undefined) return false;
    const stated = (inserted ?? (await this.row(table, id)))?.[keyed.field];
    return stated !== undefined && stated !== keyed.keyed;
  }

  /** {@link Rooted} */
  get admitted(): { table: string; id: string }[] {
    return [...this.#admitted].map(([id, table]) => ({ table, id }));
  }

  /** {@link Rooted}, {@link Seated} */
  admit(rows: readonly { table: string; id: string }[]): void {
    for (const { table, id } of rows) {
      const normalized = this.real.normalizeId(table, id);
      if (normalized !== null) this.#admitted.set(normalized, table);
    }
  }

  /** {@link Rooted} */
  async rooted(): Promise<void> {
    for (const [id, table] of this.#admitted) {
      const lineage = await this.lineages.lineage(table, id);
      const message = `${table} row ${id} held plain values as keyless, and this transaction commits it keyed or deleted: only a keyless audience's sealed field is plain.`;
      if (!(await this.stated(table, id))) throw hostedError("EMBEDDED_INVALID_ARGUMENT", message);
      if (this.#deferred !== undefined)
        this.#deferred.set(memberKey(table, id), {
          table,
          row: lineage,
          refuse: ["keyed"],
          message,
        });
      else if ((await this.#rooting(table, lineage)) === "keyed")
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", message);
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
    await this.turn.after(() => this.#patch(address));
  }

  async #patch(address: Address<PatchValue<GenericDocument>>): Promise<void> {
    const [table, id, value] = this.write(address);
    if (this.#hosted.has(table)) return await this.writer().patch(table, id, value);
    const current = await this.row(table, id);
    await this.#plain(table, value, current, id);
    this.collaborative(table, id, value, false);
    const merged = this.installation.mergeFields.get(table);
    const presence = this.#presence(table, value, false, current);
    this.#unkeyed(table, id, current, presence);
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
    this.ledger.track(table, id, true, false);
    const plain = this.plainValue(table, value);
    this.#cell(table, id, Object.keys(plain), current);
    this.#keep(table, plain, current, (field) => Object.hasOwn(plain, root(field)));
    for (const [field, held] of presence) assignField(plain, field, held);
    const patched: GenericDocument = { ...current };
    for (const [field, held] of Object.entries(plain))
      if (held === undefined) delete patched[field];
      else patched[field] = held;
    const embedded = Embedded.decode(patched);
    const filed =
      current === null ? undefined : await this.#referenced(table, current, patched, embedded);
    if (filed !== undefined) {
      const value = decodeValue(filed.value);
      plain[EMBEDDED] = value;
      if (value === undefined) delete patched[EMBEDDED];
      else patched[EMBEDDED] = value;
    }
    if (this.#changes(table, id, current, patched, Object.keys(plain)))
      this.ledger.track(table, id, true, true);
    const placed = this.#placed(table, id, patched, filed ?? embedded);
    if (placed !== undefined) {
      plain[EMBEDDED] = placed;
      patched[EMBEDDED] = placed;
    }
    bounded(
      this.#headed(table, id, patched, (field) => Object.hasOwn(plain, root(field))),
      id.length,
    );
    this.#move(table, current, patched);
    await this.#write(table, id, plain, patched);
    this.#wrote(table, id, current === null ? undefined : patched);
  }

  /** {@link Hold} */
  #changes(
    table: string,
    id: string,
    current: GenericDocument | null,
    next: GenericDocument,
    written?: readonly string[],
  ): boolean {
    if (current === null || this.#snapshot.has(memberKey(table, id))) return true;
    if (written === undefined) return !Value.equal(current, next);
    return [...written.filter((field) => field !== EMBEDDED), EMBEDDED].some(
      (field) => !Value.equal(current[field], next[field]),
    );
  }

  #wrote(table: string, id: string, row: GenericDocument | null | undefined): void {
    const key = memberKey(table, id);
    this.#snapshot.delete(key);
    this.#inserted.delete(id);
    if (row === undefined) this.#rows.delete(key);
    else this.#rows.set(key, row);
  }

  /** {@link Inline} */
  async #referenced(
    table: string,
    current: GenericDocument,
    next: GenericDocument,
    embedded: Embedded,
  ): Promise<Embedded | undefined> {
    const was = current[EMBEDDED] === next[EMBEDDED] ? embedded : Embedded.decode(current);
    const refs = await this.lineages.refs(table, next, (path, id) =>
      new Pointer(path).read(current) === id ? (was.refs[path] ?? id) : undefined,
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
    table: string,
    plain: Record<string, unknown>,
    current: GenericDocument | null,
    named: (field: string) => boolean,
  ): void {
    if (current === null) return;
    if (named(EMBEDDED))
      if (Object.hasOwn(current, EMBEDDED)) plain[EMBEDDED] = current[EMBEDDED];
      else Reflect.deleteProperty(plain, EMBEDDED);
    for (const field of this.installation.mergeFields.get(table)?.keys() ?? []) {
      if (!named(field) || Veiled.decode(plain[field]) !== undefined) continue;
      const held = fieldValue(current, field);
      if (held !== undefined) assignField(plain, field, held);
    }
  }

  async replace(...address: Address<GenericDocument>): Promise<void> {
    await this.turn.after(() => this.#replace(address));
  }

  async #replace(address: Address<GenericDocument>): Promise<void> {
    const [table, id, value] = this.write(address);
    if (this.#hosted.has(table)) return await this.writer().replace(table, id, value);
    this.#forget(table, id);
    await this.#plain(table, value, null, id);
    this.collaborative(table, id, value, true);
    this.ledger.track(table, id, true, false);
    this.#replaced.add(memberKey(table, id));
    const next: GenericDocument = this.plainValue(table, value);
    const current = await this.row(table, id);
    this.#cell(table, id, Object.keys(next), current);
    const presence = this.#presence(table, value, true, current);
    this.#unkeyed(table, id, current, presence);
    this.#keep(table, next, current, (field) => !presence.has(field));
    for (const [field, held] of presence) if (held !== undefined) assignField(next, field, held);
    const embedded = Embedded.decode(next);
    const filed =
      current === null ? undefined : await this.#referenced(table, current, next, embedded);
    const refiled = filed === undefined ? undefined : decodeValue(filed.value);
    if (refiled !== undefined) next[EMBEDDED] = refiled;
    else if (filed !== undefined) delete next[EMBEDDED];
    if (
      this.#changes(
        table,
        id,
        current,
        current === null
          ? next
          : { ...next, _id: current._id, _creationTime: current._creationTime },
      )
    )
      this.ledger.track(table, id, true, true);
    const placed = this.#placed(table, id, next, filed ?? embedded);
    if (placed !== undefined) next[EMBEDDED] = placed;
    bounded(
      this.#headed(
        table,
        id,
        next,
        (field) => presence.has(field) || !Object.hasOwn(next, root(field)),
      ),
      id.length,
    );
    this.#move(table, current, next);
    await this.writer().replace(table, id, next);
    this.#wrote(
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
    await this.turn.after(() => this.#delete(address));
  }

  async #delete(
    address: [id: GenericId<string>] | [table: string, id: GenericId<string>],
  ): Promise<void> {
    const [table, id] = address.length === 2 ? address : this.located(address[0]);
    if (this.#hosted.has(table)) return await this.writer().delete(table, id);
    this.ledger.track(table, id, true);
    this.ledger.drop(table, id);
    this.#forget(table, id);
    /** {@link Gone} */
    const audience = this.installation.audienced.has(table)
      ? await this.lineages.lineage(table, id)
      : undefined;
    await this.writer().delete(table, id);
    this.#wrote(table, id, null);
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
      this.#stored.add(at);
      this.#stands?.stands.take(table, id, field);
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
      const held = this.#before.get(key) ?? new Map<string, ConvexValue | undefined>();
      const own = [...fields.keys()].some((field) => !stood.has(`${key}\u0000${field}`));
      if (holding && own) this.#before.set(key, held);
      const stored: GenericDocument = { ...current };
      const tops = new Set<string>();
      for (const [field, value] of fields) {
        const before = fieldValue(current, field);
        const seat = stood.has(`${key}\u0000${field}`);
        if (holding && !seat && !held.has(field)) {
          const run = this.#stands?.stands.take(table, id, field);
          held.set(field, run === undefined ? before : run.before);
        }
        const known = compared.get(`${key}\u0000${field}`);
        if (
          known !== undefined && known.held === before
            ? known.unmoved
            : Value.equal(before ?? null, value ?? null)
        )
          continue;
        if (holding && seat) this.#stands?.stands.seat(table, id, field, before, value);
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
      bounded(stored, id.length);
      await this.#write(
        table,
        id,
        Object.fromEntries([...tops].map((top) => [top, stored[top]])),
        stored,
      );
      this.#wrote(table, id, stored);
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
    for (const { table, id, fields } of this.ledger.unseated(inserted, this.#born))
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
    const stands = this.#stands;
    if (stands === undefined) return out;
    for (const { table, rowId, fields } of stands.stands.read(stands.rows)) {
      const key = memberKey(table, rowId);
      const heads = this.#heads.get(key);
      const seats = stands.stands.seats(table, rowId);
      for (const [field, read] of fields) {
        const at = `${key}\u0000${field}`;
        if (this.#forgotten.has(at) || heads?.has(field) === true) continue;
        if (this.ledger.has(table, rowId, field)) continue;
        const seat = seats?.get(field);
        if (seat !== undefined && Value.equal(seat.value ?? null, read)) continue;
        fieldsOf(rows, table, rowId).set(field, read);
        out.add(at);
        this.#forgotten.add(at);
      }
    }
    return out;
  }

  /** {@link Seated} */
  async #lift(): Promise<number> {
    const rows: Rows = new Map();
    for (const [key, fields] of this.#heads) {
      const { table, rowId } = memberOf(key);
      for (const [field, read] of fields) {
        if (this.ledger.has(table, rowId, field)) continue;
        fieldsOf(rows, table, rowId).set(field, read);
        this.#lifted.add(`${key}\u0000${field}`);
        this.#stands?.stands.take(table, rowId, field);
        fields.delete(field);
      }
      if (fields.size === 0) this.#heads.delete(key);
    }
    return rows.size === 0 ? 0 : await this.#put(rows, false);
  }

  /** {@link Seated} */
  get held(): Array<{ table: string; rowId: string; field: string; value?: ConvexValue }> {
    return [...this.#before].flatMap(([key, fields]) => {
      const { table, rowId } = memberOf(key);
      return [...fields].map(([field, value]) =>
        value === undefined ? { table, rowId, field } : { table, rowId, field, value },
      );
    });
  }

  hold(
    held: readonly { table: string; rowId: string; field: string; value?: ConvexValue }[],
  ): void {
    for (const { table, rowId, field, value } of held) {
      const key = memberKey(table, rowId);
      const fields = this.#before.get(key) ?? new Map<string, ConvexValue | undefined>();
      this.#before.set(key, fields);
      if (fields.has(field)) continue;
      const run = this.#stands?.stands.take(table, rowId, field);
      fields.set(field, run === undefined ? value : run.before);
    }
  }

  /** {@link Added} */
  touches(tables: ReadonlyMap<string, unknown>): boolean {
    if (this.#moved) return true;
    for (const { table, inserted, deleted } of this.ledger.rows())
      if ((inserted || deleted) && tables.has(table)) return true;
    return false;
  }

  /** {@link Added} */
  #move(table: string, current: GenericDocument | null, next: GenericDocument): void {
    const readers = this.installation.memberships.get(table);
    if (readers === undefined || current === null) return;
    this.#moved ||= [readers.field, readers.audience].some(
      (field) => !Object.is(current[field], next[field]),
    );
  }

  /** {@link Seated}, {@link Born} */
  async unseat(): Promise<number> {
    const inserted = this.#made;
    const rows: Rows = new Map();
    for (const [key, fields] of this.#before) {
      if (inserted.has(key)) continue;
      const { table, rowId } = memberOf(key);
      for (const [field, value] of fields) {
        const at = `${key}\u0000${field}`;
        if (!this.#stored.has(at) && !this.#born.has(at) && !this.#left.has(at))
          fieldsOf(rows, table, rowId).set(field, value);
      }
    }
    return await this.#put(rows, false);
  }

  get #made(): Set<string> {
    return new Set(
      [...this.ledger.rows()].flatMap(({ table, id, inserted: made }) =>
        made ? [memberKey(table, id)] : [],
      ),
    );
  }

  /** {@link Seated} */
  leave(heads: readonly { table: string; rowId: string; name: string }[]): void {
    const inserted = this.#made;
    for (const { table, rowId, name } of heads) {
      const key = memberKey(table, rowId);
      const at = `${key}\u0000${name}`;
      const held = this.#before.get(key);
      const current = this.#rows.get(key);
      if (
        inserted.has(key) ||
        this.#born.has(at) ||
        this.#stored.has(at) ||
        held === undefined ||
        current === undefined ||
        current === null
      )
        continue;
      const before = held.get(name);
      if (before === undefined || current[name] === undefined) continue;
      this.#left.add(at);
      this.#stands?.stands.leave(table, rowId, name, before);
    }
  }

  digest(table: string, rowId: string, name: string, value: unknown): string {
    const at = `${memberKey(table, rowId)}\u0000${name}`;
    const held = this.#digests.get(at);
    if (held !== undefined && held.value === value) return held.digest;
    const hashed = digest(value);
    this.#digests.set(at, { value, digest: hashed });
    return hashed;
  }

  /** {@link Seated} */
  get seats(): Map<string, Seat> {
    const out = new Map<string, Seat>();
    for (const at of this.#left) {
      const [table = "", rowId = "", name = ""] = at.split("\u0000");
      const held = this.#rows.get(memberKey(table, rowId));
      const current =
        held === undefined || held === null ? held : this.#unstood(table, rowId, held);
      const value: unknown = current?.[name];
      if (current === undefined || current === null || value === undefined) continue;
      out.set(at, {
        digest: this.digest(table, rowId, name, value),
        rest: Folds.rest(current, name),
        ...Capture.#entries(current),
        bytes: DocumentSize.value(current),
      });
    }
    return out;
  }

  /** {@link Seated} */
  get owes(): boolean {
    return (this.#owed?.size ?? 0) > 0;
  }

  /** {@link Seated} */
  get unwritten(): Partial<Usage> {
    return Capture.unwritten(this.#owed?.values() ?? []);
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
    patched: GenericDocument,
  ): Promise<void> {
    if (this.#owed === undefined) return await this.writer().patch(id, plain);
    const key = memberKey(table, id);
    const held = this.#owed.get(key);
    this.#owed.set(key, {
      table,
      id,
      plain: { ...held?.plain, ...plain },
      bytes: DocumentSize.value(patched),
    });
  }

  /** {@link Seated} */
  async flush(): Promise<void> {
    if (this.#owed === undefined) return;
    const owed = [...this.#owed.values()];
    this.#owed.clear();
    for (const { id, plain } of owed) await this.writer().patch(id, plain);
  }

  /** {@link Seated} */
  release(): Owed[] {
    const owed = [...(this.#owed?.values() ?? [])];
    this.#owed = undefined;
    return owed;
  }

  /** {@link Snapshot} */
  async again(rows: readonly { table: string; rowId: string }[]): Promise<void> {
    this.source?.enter();
    for (const { table, rowId } of rows) {
      const key = memberKey(table, rowId);
      if (this.#rows.has(key) && !this.#snapshot.has(key)) continue;
      const id = this.real.normalizeId(table, rowId);
      this.#rows.set(key, id === null ? null : await this.real.get(table, id));
      this.#snapshot.delete(key);
      this.#transaction.add(key);
    }
  }

  /** {@link Prepared} */
  stand(stands: Stands, rows: ReadonlySet<string>): void {
    this.#stands = { stands, rows };
  }

  /** {@link Needed} */
  need(tables: ReadonlySet<string>, rows: ReadonlySet<string>): void {
    this.#need = { tables, rows };
  }

  /** {@link Needed} */
  get missed(): readonly Miss[] {
    return [...this.#missed.values()];
  }

  #miss(table: string, rowId: string, key: string): void {
    const need = this.#need;
    if (
      need === undefined ||
      !need.tables.has(table) ||
      need.rows.has(key) ||
      this.#stands?.rows.has(key) === true ||
      this.ledger.place(rowId) !== undefined
    )
      return;
    this.#missed.set(key, { table, rowId });
  }

  /** {@link Patch} */
  restore(table: string, rowId: string): void {
    this.#restoring.add(memberKey(table, rowId));
  }

  /** {@link Patch} */
  restored(table: string, rowId: string, name: string): boolean {
    return this.#restores.has(`${memberKey(table, rowId)}\u0000${name}`);
  }

  /** {@link Patch} */
  get restores(): Array<{ table: string; rowId: string; field: string }> {
    return [...this.#restores].map((at) => {
      const [table = "", rowId = "", field = ""] = at.split("\u0000");
      return { table, rowId, field };
    });
  }

  /** {@link Patch} */
  took(
    fields: readonly { table: string; rowId: string; field: string }[],
    restored: readonly { table: string; rowId: string; field: string }[],
  ): void {
    for (const { table, rowId, field } of fields)
      this.#restores.delete(`${memberKey(table, rowId)}\u0000${field}`);
    for (const { table, rowId, field } of restored)
      this.#restores.add(`${memberKey(table, rowId)}\u0000${field}`);
  }

  stood(table: string, rowId: string): ReadonlyMap<string, ConvexValue> | undefined {
    return this.#stands?.stands.get(table, rowId, this.#stands.rows);
  }

  head(table: string, rowId: string, field: string, read: ConvexValue, born = false): void {
    const key = memberKey(table, rowId);
    const held = this.#heads.get(key) ?? new Map<string, ConvexValue>();
    held.set(field, read);
    this.#heads.set(key, held);
    if (born) this.#born.add(`${key}\u0000${field}`);
  }

  /** {@link Snapshot} */
  #headed(
    table: string,
    id: string,
    row: GenericDocument,
    written: (field: string) => boolean,
  ): GenericDocument {
    const heads = this.#heads.get(memberKey(table, id));
    if (heads === undefined) return row;
    const sized: GenericDocument = { ...row };
    for (const [field, read] of heads) if (!written(field)) assignField(sized, field, read);
    return sized;
  }

  /** {@link Born} */
  bear(table: string, rowId: string, field: string): void {
    this.#born.add(`${memberKey(table, rowId)}\u0000${field}`);
  }

  /** {@link Seated} */
  lifted(table: string, rowId: string, field: string): boolean {
    return this.#lifted.has(`${memberKey(table, rowId)}\u0000${field}`);
  }

  /** {@link Seated} */
  forget(fields: readonly { table: string; rowId: string; field: string }[]): void {
    for (const { table, rowId, field } of fields) {
      const key = memberKey(table, rowId);
      this.#forgotten.add(`${key}\u0000${field}`);
      const held = this.#heads.get(key);
      held?.delete(field);
      if (held?.size === 0) this.#heads.delete(key);
    }
  }

  /** {@link Hold} */
  handed(table: string, rowId: string): boolean {
    return this.#handed.has(memberKey(table, rowId));
  }

  /** {@link Hold} */
  transacted(table: string, rowId: string): boolean {
    const key = memberKey(table, rowId);
    return this.#transaction.has(key) || this.#before.has(key) || this.ledger.plain(rowId);
  }

  /** {@link Single} */
  async scanned<T>(read: () => Promise<T>): Promise<T> {
    if (this.writes === undefined) this.page();
    return await read();
  }

  async paginated(
    read: () => Promise<PaginationResult<GenericDocument>>,
  ): Promise<PaginationResult<GenericDocument>> {
    if (this.writes === undefined) this.page();
    const page = await read();
    for (const row of page.page) {
      this.paged.documentsRead += 1;
      this.paged.bytesRead += DocumentSize.value(row);
      this.paged.databaseQueries += 1;
    }
    return page;
  }

  /** {@link Single} */
  page(): void {
    if (this.#paged)
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "This query function ran multiple paginated queries. Convex only supports a single paginated query in each query function.",
      );
    this.#paged = true;
  }

  async known(table: string, id: string): Promise<GenericDocument | null> {
    const held = this.#rows.get(memberKey(table, id));
    if (held !== undefined) return held;
    const found = this.real.normalizeId(table, id);
    return found === null ? null : this.row(table, found);
  }

  /** {@link Patch} */
  async frame(
    pushed: readonly {
      readonly table: string;
      readonly rowId: string;
      readonly field: string;
      readonly hosted: string;
    }[],
  ): Promise<void> {
    if (this.source === undefined || pushed.length === 0) return;
    const asked = [];
    for (const { hosted, ...field } of pushed)
      asked.push({ pushed: field, row: await this.base(field.table, hosted) });
    await this.source.frame(asked);
  }

  /** {@link Faithful}, {@link Patch} */
  async faithful(
    pushed: { readonly table: string; readonly rowId: string; readonly field: string },
    rowId: string,
    expected: ConvexValue | undefined,
    restored = false,
  ): Promise<boolean> {
    if (this.source === undefined) return true;
    const row = await this.base(pushed.table, rowId);
    return await this.source.faithful(pushed, rowId, row, expected, restored);
  }

  #unkeyed(
    table: string,
    id: string,
    current: GenericDocument | null,
    presence: ReadonlyMap<string, unknown>,
  ): void {
    if (current === null || presence.size === 0) return;
    const key = memberKey(table, id);
    const held = this.#keyed.get(key) ?? new Map<string, ConvexValue | undefined>();
    this.#keyed.set(key, held);
    for (const field of presence.keys())
      if (!held.has(field)) held.set(field, fieldValue(current, field));
  }

  /** {@link Removed} */
  async found(table: string, id: string): Promise<GenericDocument | null> {
    const row = await this.base(table, id);
    const key = memberKey(table, id);
    const moved = this.#keyed.get(key);
    if (row === null || moved === undefined) return row;
    const seated = this.#before.get(key);
    const out: GenericDocument = { ...row };
    for (const [field, value] of moved)
      if (seated?.has(field) !== true) assignField(out, field, value ?? DELETE_FIELD);
    return out;
  }

  /** {@link Seated} */
  async base(table: string, id: string): Promise<GenericDocument | null> {
    const row = await this.known(table, id);
    const held = this.#before.get(memberKey(table, id));
    if (row === null) return row;
    const unstood = this.#unstood(table, id, row);
    if (held === undefined) return unstood;
    const based: GenericDocument = { ...unstood };
    for (const [field, value] of held) assignField(based, field, value ?? DELETE_FIELD);
    return based;
  }

  /** {@link Seated} */
  #unstood(table: string, id: string, row: GenericDocument): GenericDocument {
    const seats = this.#stands?.stands.seats(table, id);
    if (seats === undefined) return row;
    const out: GenericDocument = { ...row };
    for (const [field, { before }] of seats) assignField(out, field, before ?? DELETE_FIELD);
    return out;
  }

  async visible(table: string, id: string): Promise<GenericDocument | null> {
    return await this.#held(table, await this.known(table, id));
  }

  /** {@link Owned} */
  async row(table: string, id: GenericId<string>): Promise<GenericDocument | null> {
    const key = memberKey(table, id);
    const cached = this.#rows.get(key);
    if (cached !== undefined) return cached;
    const { row: current, stale } =
      this.source?.snapshots(table, id) === true
        ? await this.source.read(table, id)
        : { row: await this.real.get(table, id), stale: false };
    (stale ? this.#snapshot : this.#transaction).add(key);
    this.#rows.set(key, current);
    if (current !== null) this.lineages.learn(table, id);
    return current;
  }

  async #held(table: string, row: GenericDocument | null): Promise<GenericDocument | null> {
    return row === null ? null : ((await this.#projected(table, [row], false))[0] ?? null);
  }

  async project(
    table: string,
    row: GenericDocument | null,
    met: readonly string[] = [],
  ): Promise<GenericDocument | null> {
    return row === null ? null : ((await this.projectRows(table, [row], met))[0] ?? null);
  }

  async projectRows(
    table: string,
    values: GenericDocument[],
    met: readonly string[] = [],
  ): Promise<GenericDocument[]> {
    return await this.#projected(table, values, true, met);
  }

  indexed(table: string, index: string): readonly string[] {
    return this.installation.indexes.get(table)?.get(index) ?? [];
  }

  /** {@link Snapshot}, {@link Absent} */
  async #projected(
    table: string,
    values: GenericDocument[],
    queried: boolean,
    met: readonly string[] = [],
  ): Promise<GenericDocument[]> {
    const roomed = this.installation.roomed(table);
    const declared = this.installation.mergeFields.get(table);
    if (declared === undefined && this.writes === undefined && this.reads === undefined)
      return values.map((value) => Capture.#bare(queried ? value : Value.clone(value)));
    const out: GenericDocument[] = [];
    const mergeFields = declared === undefined ? [] : [...declared.keys()];
    for (const value of values) {
      const rowId = typeof value._id === "string" ? value._id : "";
      this.lineages.learn(table, rowId);
      const row: GenericDocument = declared === undefined ? value : { ...value };
      const viewing =
        declared === undefined || this.views === undefined
          ? new Map<string, Kind>()
          : this.views.held(table, value);
      if (declared !== undefined) {
        const key = memberKey(table, rowId);
        this.#miss(table, rowId, key);
        for (const [field, held] of Object.entries(
          (await this.source?.overlay(table, value)) ?? {},
        ))
          assignField(row, field, held ?? DELETE_FIELD);
        for (const [field, read] of this.stood(table, rowId) ?? [])
          if (!this.#forgotten.has(`${key}\u0000${field}`)) {
            viewing.delete(field);
            assignField(row, field, read);
          }
        for (const [field, read] of this.#heads.get(key) ?? []) {
          viewing.delete(field);
          assignField(row, field, read);
        }
        for (const [field, written] of this.ledger.written(table, rowId)) {
          viewing.delete(field);
          assignField(row, field, written === null ? DELETE_FIELD : written);
        }
      }
      if (this.writes !== undefined) {
        const key = memberKey(table, rowId);
        this.#handed.add(key);
        if (queried) this.#transaction.add(key);
        if (queried && (!this.#rows.has(key) || this.#snapshot.has(key))) {
          this.#rows.set(key, value);
          this.#snapshot.delete(key);
        }
        this.#read.add(key);
        const handed = Value.clone(Capture.#bare(row));
        this.#view(handed, table, value, viewing);
        out.push(roomed ? this.#watch(table, rowId, handed, met) : handed);
        continue;
      }
      this.#view(row, table, value, viewing);
      const embedded = Embedded.decode(row);
      const fields = Capture.#bare(row);
      const merged = mergeFields.filter(
        (field) =>
          fieldValue(fields, field) !== undefined && Veiled.decode(fields[field]) === undefined,
      );
      const kinds = this.installation.kinds.get(table);
      const captured: QueryRow = {
        table,
        rowId,
        fields,
        mergeFields: merged,
        /** {@link Capability} */
        disclosed: merged.map((field) => ({
          field,
          digest: disclosedOf(value, field, HeldKind.decode(kinds?.get(field))),
        })),
      };
      const versions = embedded.shown;
      if (versions !== undefined) captured.embedded = versions;
      const units = embedded.units;
      if (units.length > 0) captured.units = units;
      Object.assign(captured, Embedded.inline(embedded));
      this.#members.set(rowId, captured);
      /** {@link Owned} */
      out.push(this.#tracked(rowId, declared, Value.clone(fields)));
    }
    return out;
  }

  /** {@link Hosted} */
  #view(
    handed: GenericDocument,
    table: string,
    stored: GenericDocument,
    viewing: ReadonlyMap<string, Kind>,
  ): void {
    const views = this.views;
    if (views === undefined) return;
    for (const [name, kind] of viewing)
      Object.defineProperty(handed, name, {
        get: () => {
          const read = Value.clone(views.read(table, stored, name, kind));
          assignField(handed, name, read);
          return read;
        },
        set: (written: unknown) => {
          assignField(handed, name, written);
        },
        enumerable: true,
        configurable: true,
      });
  }

  /** {@link Versioned} */
  static #bare(this: void, row: GenericDocument): GenericDocument {
    if (!Object.hasOwn(row, EMBEDDED)) return row;
    const { [EMBEDDED]: _held, ...rest } = row;
    return rest;
  }

  /** {@link Versioned} */
  static #entries(this: void, row: GenericDocument): { entries?: Record<string, unknown> } {
    const entries = Embedded.decode(row).shown;
    return entries === undefined ? {} : { entries };
  }

  add(rows: QueryRow[]): void {
    for (const row of rows) {
      this.#handed.add(memberKey(row.table, row.rowId));
      if (!this.#members.has(row.rowId)) this.#members.set(row.rowId, row);
      this.nested.set(row.rowId, row);
      for (const field of row.mergeFields) this.#note(row.rowId, root(field));
    }
  }

  /** {@link Ranked} */
  get cells(): ReadonlyMap<string, { readonly cells: ReadonlySet<string> }> {
    return this.#cells;
  }

  /** {@link Ranked} */
  place(): void {
    this.#placing = true;
  }

  /** {@link Ranked} */
  get placed(): Placed[] {
    if (!this.#placing) return [];
    return [...this.#cells.keys()].flatMap((key) => {
      const { table, rowId } = memberOf(key);
      if (!this.ledger.inserted(rowId)) return [];
      const unit = this.#unit(table, rowId, this.left(table, rowId));
      return unit === undefined ? [] : [{ table, rowId, unit }];
    });
  }

  /** {@link Ranked} */
  #placed(
    table: string,
    id: string,
    row: GenericDocument,
    embedded: Embedded,
  ): ConvexValue | undefined {
    const unit = this.#unit(table, id, row);
    if (unit === undefined) return undefined;
    const cell = this.#cells.get(memberKey(table, id));
    const named = new Map(
      (embedded.held === cell?.held ? cell.found : embedded.units).map((held) => [held.unit, held]),
    );
    named.set(unit.unit, unit);
    const placed = new Embedded(
      embedded.versions,
      [...named.values()],
      embedded.lineage,
      embedded.refs,
    );
    const versions = valueObject(valueObject(row[EMBEDDED])?.["versions"]);
    return {
      ...(versions === undefined || Object.keys(versions).length === 0 ? {} : { versions }),
      units: placed.units,
      ...Embedded.inline(placed),
    };
  }

  /** {@link Ranked} */
  #unit(table: string, rowId: string, row: GenericDocument | undefined): Unit | undefined {
    const written = this.#cells.get(memberKey(table, rowId));
    if (
      !this.#placing ||
      row === undefined ||
      written === undefined ||
      written.cells.size === 0 ||
      !this.installation.roomed(table)
    )
      return undefined;
    const room = this.installation.room(table, rowId, row);
    return new UnitRow({
      table,
      rowId,
      unit: "",
      ...(typeof room === "string" ? { room } : {}),
    }).unit(written.found.find(({ unit }) => unit === "") ?? null, [{}], [...written.cells]);
  }

  /** {@link Ranked} */
  left(table: string, id: string): GenericDocument | undefined {
    return this.#rows.get(memberKey(table, id)) ?? this.#inserted.get(id) ?? undefined;
  }

  /** {@link SupersededLaw} */
  get seen(): ReadonlySet<string> {
    return this.#read;
  }

  /** {@link SupersededLaw} */
  get fields(): ReadonlySet<string> {
    return this.#watched.fields;
  }

  /** {@link SupersededLaw} */
  #watch(
    table: string,
    rowId: string,
    row: GenericDocument,
    met: readonly string[],
  ): GenericDocument {
    for (const field of met) this.#watched.field(table, rowId, root(field));
    return this.#watched.row(table, rowId, row);
  }

  #cell(
    table: string,
    id: string,
    fields: readonly string[],
    current: GenericDocument | null,
  ): void {
    const key = memberKey(table, id);
    let written = this.#cells.get(key);
    if (written === undefined) {
      const embedded = Embedded.decode(current);
      written = { cells: new Set<string>(), held: embedded.held, found: embedded.units };
      this.#cells.set(key, written);
    }
    for (const field of fields) if (!field.startsWith("_")) written.cells.add(field);
  }

  /** {@link Accessors} */
  #tracked(
    key: string,
    declared: ReadonlyMap<string, unknown> | undefined,
    row: GenericDocument,
  ): GenericDocument {
    if (declared === undefined || this.#sealed) return row;
    for (const top of new Set([...declared.keys()].map(root))) {
      if (!Object.hasOwn(row, top)) continue;
      let held = row[top];
      Object.defineProperty(row, top, {
        enumerable: true,
        configurable: true,
        get: () => {
          this.#note(key, top);
          return held;
        },
        set: (value: GenericDocument[string]) => {
          held = value;
        },
      });
    }
    return row;
  }

  #note(key: string, top: string): void {
    if (this.#sealed) return;
    const held = this.#touched.get(key);
    if (held === undefined) this.#touched.set(key, new Set([top]));
    else held.add(top);
  }

  /** {@link Accessors}, {@link Capability} */
  read(result?: unknown): QueryRow[] {
    this.#sealed = true;
    this.#watched.seal();
    if (result !== undefined) this.#returned(result);
    const out: QueryRow[] = [];
    for (const [key, row] of this.#members) {
      if (result === undefined || row.mergeFields.length === 0 || this.nested.get(key) === row) {
        out.push(row);
        continue;
      }
      const touched = this.#touched.get(key);
      const lazy = row.mergeFields.filter(
        (field) =>
          touched?.has(root(field)) !== true && fieldValue(row.fields, field) !== undefined,
      );
      if (lazy.length === 0) {
        out.push(row);
        continue;
      }
      const fields: GenericDocument = { ...row.fields };
      for (const top of new Set(lazy.map(root))) delete fields[top];
      out.push({
        ...row,
        fields,
        mergeFields: row.mergeFields.filter((field) => !lazy.includes(field)),
        lazy,
      });
    }
    return out;
  }

  /** {@link Returned} */
  #returned(value: unknown): void {
    const stack = [value];
    for (let next = stack.pop(); next !== undefined; next = stack.pop()) {
      if (Array.isArray(next)) {
        const items: readonly unknown[] = next;
        stack.push(...items);
        continue;
      }
      if (typeof next !== "object" || next === null || next instanceof ArrayBuffer) continue;
      const descriptors = Object.getOwnPropertyDescriptors(next);
      const id: unknown = descriptors._id?.get?.call(next) ?? descriptors._id?.value;
      const key = typeof id === "string" && this.#members.has(id) ? id : undefined;
      for (const [name, descriptor] of Object.entries(descriptors))
        if (descriptor.get === undefined) stack.push(descriptor.value);
        else if (key !== undefined) {
          const touched = this.#touched.get(key);
          if (touched === undefined) this.#touched.set(key, new Set([name]));
          else touched.add(name);
        }
    }
  }

  /** {@link Seated} */
  clearMaterialized(rows?: readonly { table: string; rowId: string }[]): void {
    this.source?.enter();
    if (rows === undefined) {
      this.#rows.clear();
      this.#snapshot.clear();
      this.#inserted.clear();
    } else
      for (const { table, rowId } of rows) {
        this.#rows.delete(memberKey(table, rowId));
        this.#snapshot.delete(memberKey(table, rowId));
        this.#inserted.delete(rowId);
      }
  }

  /** {@link Written} */
  async changes(digests: Digests): Promise<Change[]> {
    const changes = [];
    for (const { table, id, inserted } of this.ledger.rows()) {
      const known = this.#inserted.get(id) ?? (await this.known(table, id));
      const stood = known === null ? null : this.#unstood(table, id, known);
      const current = stood === null ? null : Capture.#bare(stood);
      if (
        current === null
          ? inserted
          : !inserted &&
            (this.#read.has(memberKey(table, id)) || !this.#replaced.has(memberKey(table, id)))
      )
        continue;
      const change = digests.change(
        this.installation,
        table,
        id,
        current,
        inserted,
        stood === null ? {} : Embedded.inline({ refs: Embedded.decode(stood).refs }),
      );
      if (change !== undefined) changes.push(change);
    }
    return changes;
  }

  private writer(): HostedWriter {
    if (this.writes === undefined)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "A replicated query cannot write.");
    return this.writes;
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
  private collaborative(
    table: string,
    id: string,
    value: PatchValue<GenericDocument>,
    whole: boolean,
  ): void {
    const row = memberKey(table, id);
    const restoring = this.#restoring.delete(row);
    const declared = this.installation.mergeFields.get(table);
    if (!declared) return;
    for (const [field, definition] of declared) {
      if (Veiled.decode(value[field]) !== undefined) continue;
      const named = Object.hasOwn(value, field) && value[field] !== undefined;
      const removed = !named && (whole || Object.hasOwn(value, field));
      if (!named && !removed) continue;
      if (removed && definition.optional !== true)
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          `${whole ? "replace names" : "patch removes"} a required collaborative field; ${table}.${field} is missing`,
        );
      if (named && value[field] === null)
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          `${table}.${field} is a collaborative field, which holds no null`,
        );
      this.ledger.write(table, id, field, named ? (value[field] ?? null) : null);
      if (restoring) this.#restores.add(`${row}\u0000${field}`);
      else this.#restores.delete(`${row}\u0000${field}`);
    }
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
    for (const field of this.installation.mergeFields.get(table)?.keys() ?? []) {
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
    for (const field of fields.keys())
      if (Veiled.decode(fieldValue(plain, field)) === undefined)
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

const DELETE_FIELD = Symbol("delete field");

/** {@link Document} */
export function bounded(
  row: Record<string, unknown>,
  id: number | ((shortest: number) => number),
): Record<string, unknown> {
  let stored = row;
  for (const field of Object.keys(row)) {
    const value = row[field];
    if (value !== undefined && value !== DELETE_FIELD) continue;
    stored = Object.fromEntries(
      Object.entries(row).filter(([, held]) => held !== undefined && held !== DELETE_FIELD),
    );
    break;
  }
  let measured: ReturnType<typeof Value.measure>;
  try {
    measured = Value.measure(stored);
  } catch (error) {
    if (error instanceof EmbeddedError) throw hostedFailure(error);
    throw error;
  }
  const { nesting } = measured;
  const shortest = DocumentSize.measure(stored, LIMITS.shortestId, measured.own);
  const length = typeof id === "number" ? id : id(shortest);
  const bytes = stored._id === undefined ? shortest - LIMITS.shortestId + length : shortest;
  const oversized = DocumentSize.refusal(bytes) ?? Value.nested(nesting);
  if (oversized !== undefined) throw inadmissible("limitExceeded", oversized);
  return stored;
}

/** {@link Owned} */
function owned<V extends PatchValue<GenericDocument>>(value: V): V {
  const copy: V = { ...value };
  for (const field of Object.keys(value)) {
    const held: unknown = value[field];
    if (typeof held === "object" && held !== null) assignField(copy, field, Value.clone(held));
  }
  return copy;
}

function assignField(value: Record<string, unknown>, field: string, written: unknown): void {
  if (written === DELETE_FIELD) delete value[field];
  else
    Object.defineProperty(value, field, {
      value: written,
      writable: true,
      enumerable: true,
      configurable: true,
    });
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
